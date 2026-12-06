//! The update check: starting the background release lookup, the curl and
//! PowerShell fetchers it runs, comparing what they find with the running
//! build, and applying the result to the status line and status bar.

use super::*;
#[cfg(not(target_os = "windows"))]
use std::process::Command;

impl Baboon {
    /// Applies `WorkerMessage::UpdateCheckFinished` to the application status.
    ///
    /// A found update reports itself through the status bar's own notification,
    /// so the status line never repeats it — but a check the user asked for
    /// still has to clear the "Checking for updates..." it put there. Only news
    /// that has nowhere else to go, like "up to date" or a failure, is written
    /// here, and a `silent` startup check does not write even that.
    ///
    /// `channel` is the channel the check asked about. A check started before
    /// the channel changed lands after the switch forgot the old verdict, so it
    /// is dropped rather than announce a release for a channel no longer
    /// chosen. Returns whether it was dropped.
    pub(in crate::app) fn handle_update_check_finished(
        &mut self,
        silent: bool,
        channel: UpdateChannel,
        result: Result<UpdateCheckResult, String>,
    ) -> bool {
        if channel != self.model.prefs.update_channel {
            return true;
        }
        match result {
            Ok(result) => {
                let outdated = is_update_available(&result);
                if !silent {
                    if outdated {
                        self.model.clear_status();
                    } else {
                        self.model.info(update_check_status(&result));
                    }
                }
                self.shell.last_update_check = Some(result);
            }
            Err(error) => {
                self.shell.last_update_check = None;
                if !silent {
                    self.model.error(update_check_error_status(channel, &error));
                }
            }
        }
        false
    }

}

/// Names the running build the way the active channel identifies builds — by
/// version, and by commit too once one is baked in.
fn running_build_description() -> String {
    let version = env!("CARGO_PKG_VERSION");
    if BABOON_BUILD_COMMIT.is_empty() {
        format!("Baboon {version}")
    } else {
        format!("Baboon {version} ({})", short_commit(BABOON_BUILD_COMMIT))
    }
}

pub(in crate::app) fn fetch_latest_release(channel: UpdateChannel) -> Result<UpdateCheckResult, String> {
    let api_url = match channel {
        UpdateChannel::Stable => BABOON_STABLE_RELEASE_API,
        UpdateChannel::Development => BABOON_DEV_RELEASE_API,
    };
    #[cfg(target_os = "windows")]
    {
        fetch_latest_release_powershell(channel, api_url)
    }
    #[cfg(not(target_os = "windows"))]
    {
        fetch_latest_release_curl(channel, api_url)
    }
}

/// How long either fetcher waits for GitHub before giving up, in seconds. A
/// string because both hand it straight to a command line.
const UPDATE_CHECK_TIMEOUT_SECONDS: &str = "15";

/// Sentinel returned by the fetchers when the channel's release does not exist
/// (HTTP 404). The handler turns it into channel-specific wording.
pub(in crate::app) const NO_PUBLIC_RELEASE_MESSAGE: &str = "__baboon_no_release__";

#[cfg(target_os = "windows")]
fn fetch_latest_release_powershell(
    channel: UpdateChannel,
    api_url: &str,
) -> Result<UpdateCheckResult, String> {
    let script = format!(
        "$ErrorActionPreference = 'Stop'; \
         $headers = @{{ 'User-Agent' = 'Baboon' }}; \
         try {{ \
             $release = Invoke-RestMethod -UseBasicParsing -TimeoutSec {UPDATE_CHECK_TIMEOUT_SECONDS} -Headers $headers -Uri '{api_url}'; \
             [Console]::Out.WriteLine($release.tag_name); \
             [Console]::Out.WriteLine($release.html_url); \
             [Console]::Out.WriteLine($release.target_commitish); \
         }} catch {{ \
             $statusCode = $null; \
             if ($_.Exception.Response -ne $null) {{ \
                 $statusCode = [int]$_.Exception.Response.StatusCode; \
             }} \
             if ($statusCode -eq 404) {{ \
                 [Console]::Out.WriteLine('__BABOON_NO_PUBLIC_RELEASE__'); \
                 exit 0; \
             }} \
             [Console]::Error.WriteLine($_.Exception.Message); \
             exit 1; \
         }}"
    );
    let output = background_command("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            &script,
        ])
        .output()
        .map_err(|error| format!("Could not run PowerShell: {error}"))?;
    parse_latest_release_lines(
        channel,
        &output.stdout,
        &output.stderr,
        output.status.success(),
    )
}

#[cfg(not(target_os = "windows"))]
fn fetch_latest_release_curl(
    channel: UpdateChannel,
    api_url: &str,
) -> Result<UpdateCheckResult, String> {
    let output = Command::new("curl")
        .args([
            "-sSL",
            // A black-holed network would otherwise leave the worker, and
            // "Checking for updates...", waiting forever.
            "--max-time",
            UPDATE_CHECK_TIMEOUT_SECONDS,
            "-w",
            "\n%{http_code}",
            "-H",
            "User-Agent: Baboon",
            api_url,
        ])
        .output()
        .map_err(|error| format!("Could not run curl: {error}"))?;
    if !output.status.success() {
        return Err(command_error(&output.stderr));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let Some((body, status_code)) = text.rsplit_once('\n') else {
        return Err("GitHub response did not include an HTTP status".to_owned());
    };
    if status_code.trim() == "404" {
        return Err(NO_PUBLIC_RELEASE_MESSAGE.to_owned());
    }
    if status_code.trim() != "200" {
        return Err(format!("GitHub returned HTTP {}", status_code.trim()));
    }
    let value: Value = serde_json::from_str(body)
        .map_err(|error| format!("GitHub returned invalid JSON: {error}"))?;
    let latest_tag = value
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if latest_tag.is_empty() {
        return Err("GitHub response did not include a release tag".to_owned());
    }
    let release_url = value
        .get("html_url")
        .and_then(Value::as_str)
        .filter(|url| !url.trim().is_empty())
        .unwrap_or(BABOON_RELEASES_URL)
        .to_owned();
    let commit = value
        .get("target_commitish")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    Ok(UpdateCheckResult {
        channel,
        latest_tag,
        release_url,
        commit,
    })
}

#[cfg(any(target_os = "windows", test))]
fn parse_latest_release_lines(
    channel: UpdateChannel,
    stdout: &[u8],
    stderr: &[u8],
    success: bool,
) -> Result<UpdateCheckResult, String> {
    if !success {
        return Err(command_error(stderr));
    }
    let text = String::from_utf8_lossy(stdout);
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let latest_tag = lines.next().unwrap_or_default().to_owned();
    if latest_tag == "__BABOON_NO_PUBLIC_RELEASE__" {
        return Err(NO_PUBLIC_RELEASE_MESSAGE.to_owned());
    }
    if latest_tag.is_empty() {
        return Err("GitHub response did not include a release tag".to_owned());
    }
    let release_url = lines
        .next()
        .filter(|url| !url.is_empty())
        .unwrap_or(BABOON_RELEASES_URL)
        .to_owned();
    let commit = lines.next().unwrap_or_default().to_owned();
    Ok(UpdateCheckResult {
        channel,
        latest_tag,
        release_url,
        commit,
    })
}

fn command_error(stderr: &[u8]) -> String {
    let message = String::from_utf8_lossy(stderr).trim().to_owned();
    if message.is_empty() {
        "command exited without an error message".to_owned()
    } else {
        message
    }
}

/// Whether `result` describes a build newer than the running one.
///
/// The two channels answer this from different evidence. A stable release
/// carries a version to compare against `CARGO_PKG_VERSION`. A development
/// release is republished under the same `dev` tag every time, so its only
/// identity is its commit — anything other than an exact match with the commit
/// this binary was built from means a different build is on offer, including
/// the case where our own commit is unknown.
pub(in crate::app) fn is_update_available(result: &UpdateCheckResult) -> bool {
    match result.channel {
        UpdateChannel::Stable => is_newer_release(&result.latest_tag, env!("CARGO_PKG_VERSION")),
        UpdateChannel::Development => !is_same_commit(BABOON_BUILD_COMMIT, &result.commit),
    }
}

/// Whether two commit strings name the same build.
///
/// The `-dirty` marker is ignored: a working-tree build sitting on the same
/// commit as the published one has nothing to download. Comparing it literally
/// would instead announce an update on every single launch of every local
/// build. An empty value is unknown, and unknown never counts as a match.
fn is_same_commit(left: &str, right: &str) -> bool {
    let left = base_commit(left);
    let right = base_commit(right);
    !left.is_empty() && !right.is_empty() && left.eq_ignore_ascii_case(right)
}

/// A commit without its working-tree marker.
fn base_commit(commit: &str) -> &str {
    commit.strip_suffix("-dirty").unwrap_or(commit)
}

/// Describes what a check found, in prose.
///
/// No release URL: wherever an available update is shown, it is shown as a
/// link, and a bare URL in a sentence would only duplicate it.
pub(in crate::app) fn update_check_status(result: &UpdateCheckResult) -> String {
    let current = env!("CARGO_PKG_VERSION");
    match result.channel {
        UpdateChannel::Stable => {
            if is_update_available(result) {
                format!(
                    "Update available: {} (current {current})",
                    result.latest_tag
                )
            } else {
                format!("Baboon is up to date ({current})")
            }
        }
        UpdateChannel::Development => {
            let offered = short_commit(&result.commit);
            if !is_update_available(result) {
                return format!("Running the latest development build ({offered})");
            }
            let running = if BABOON_BUILD_COMMIT.is_empty() {
                "this build's commit is unknown".to_owned()
            } else {
                format!("built from {}", short_commit(BABOON_BUILD_COMMIT))
            };
            format!("Development build available: {offered} (current {current}, {running})")
        }
    }
}

/// Turns a fetch failure into a sentence, giving the "no such release" sentinel
/// wording that names the channel it came from.
pub(in crate::app) fn update_check_error_status(channel: UpdateChannel, error: &str) -> String {
    if error != NO_PUBLIC_RELEASE_MESSAGE {
        return format!("Update check failed: {error}");
    }
    match channel {
        UpdateChannel::Stable => "No public Baboon releases found yet".to_owned(),
        UpdateChannel::Development => "No development builds have been published yet".to_owned(),
    }
}

/// Whether release `latest` is newer than `current`, by semantic-version
/// precedence: the numbers first, then, at equal numbers, a pre-release
/// (`1.0.0-rc.1`) comes before the release it leads up to (`1.0.0`).
/// Pre-releases of the same numbers are not ranked against each other.
fn is_newer_release(latest: &str, current: &str) -> bool {
    let (latest_numbers, latest_pre) = version_numbers(latest);
    let (current_numbers, current_pre) = version_numbers(current);
    let max_len = latest_numbers.len().max(current_numbers.len());
    for index in 0..max_len {
        let latest_part = latest_numbers.get(index).copied().unwrap_or(0);
        let current_part = current_numbers.get(index).copied().unwrap_or(0);
        if latest_part != current_part {
            return latest_part > current_part;
        }
    }
    current_pre && !latest_pre
}

/// A version's numeric parts, and whether it carries a pre-release suffix.
/// Everything after the first `-` or `+` is the suffix, so its own numbers
/// (`rc.1`) never pass for extra version parts.
fn version_numbers(version: &str) -> (Vec<u64>, bool) {
    let version = version.trim().trim_start_matches(['v', 'V']);
    let (core, suffix) = match version.find(['-', '+']) {
        Some(at) => (&version[..at], Some(&version[at..])),
        None => (version, None),
    };
    let numbers = core
        .split(|ch: char| !ch.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse::<u64>().ok())
        .collect();
    // Build metadata (`+abc`) does not make a pre-release.
    (numbers, suffix.is_some_and(|suffix| suffix.starts_with('-')))
}

impl Baboon {
    /// Starts the non-blocking release lookup and returns its result through `WorkerMessage`.
    ///
    /// A `silent` check announces neither its start nor an uneventful result —
    /// that is the automatic startup check, which must not spend the status
    /// line on "up to date" or on a failure the user never asked about.
    pub(in crate::app) fn begin_check_for_updates(&mut self, ctx: &egui::Context, silent: bool) {
        if !silent {
            self.model.info("Checking for updates...");
        }
        let channel = self.model.prefs.update_channel;
        spawn_worker(
            &self.tx,
            ctx,
            move || WorkerMessage::UpdateCheckFinished { silent, channel, result: fetch_latest_release(channel) },
            move |error| WorkerMessage::UpdateCheckFinished {
                silent,
                channel,
                result: Err(format!("The update check crashed: {error}")),
            },
        );
    }


}

impl Model {
    /// Whether the automatic startup check should run.
    pub(in crate::app) fn should_check_updates_on_startup(&self) -> bool {
        self.prefs.check_updates_on_startup
    }
}

impl ShellFeature {
    /// The last check's result while it is actually an update. The status
    /// line expires on a timer, so this is what keeps the news reachable after
    /// a silent startup check.
    pub(in crate::app) fn available_update(&self) -> Option<&UpdateCheckResult> {
        self.last_update_check.as_ref().filter(|result| is_update_available(result))
    }

    /// One sentence on where this build stands: the last check's verdict when
    /// there has been one, otherwise a description of what is running.
    pub(in crate::app) fn update_check_summary(&self) -> String {
        match self.last_update_check.as_ref() {
            Some(result) => update_check_status(result),
            None => format!("This build: {}", running_build_description()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(channel: UpdateChannel, tag: &str, commit: &str) -> UpdateCheckResult {
        UpdateCheckResult {
            channel,
            latest_tag: tag.to_owned(),
            release_url: "https://example.invalid/release".to_owned(),
            commit: commit.to_owned(),
        }
    }

    #[test]
    fn stable_channel_compares_release_tags_against_the_package_version() {
        let current = env!("CARGO_PKG_VERSION");
        assert!(!is_update_available(&release(
            UpdateChannel::Stable,
            current,
            ""
        )));
        assert!(is_update_available(&release(
            UpdateChannel::Stable,
            "v999.0.0",
            ""
        )));
        assert!(!is_update_available(&release(
            UpdateChannel::Stable,
            "v0.0.1",
            ""
        )));
    }

    #[test]
    fn a_final_release_is_newer_than_its_own_pre_release_and_not_the_reverse() {
        assert!(is_newer_release("v1.0.0", "1.0.0-rc.1"));
        assert!(is_newer_release("v1.0.0", "1.0.0-beta.2"));
        assert!(!is_newer_release("v1.0.0-rc.1", "1.0.0"));
        assert!(!is_newer_release("v1.0.0", "1.0.0"));
        assert!(!is_newer_release("v1.0.0+build.5", "1.0.0"));
        assert!(is_newer_release("v1.0.1-rc.1", "1.0.0"));
    }

    #[test]
    fn a_check_for_a_channel_no_longer_chosen_is_dropped() {
        let mut app = crate::app::loose_fixture::app();
        app.model.prefs.update_channel = UpdateChannel::Stable;
        app.model.info("Checking for updates...");
        let dropped = app.handle_update_check_finished(
            false,
            UpdateChannel::Development,
            Ok(release(UpdateChannel::Development, "dev", "0123456789abcdef")),
        );
        assert!(dropped);
        assert!(app.shell.available_update().is_none());
        assert!(app.shell.last_update_check.is_none());

        // A failure is worded for the channel it checked.
        app.model.prefs.update_channel = UpdateChannel::Development;
        let dropped = app.handle_update_check_finished(
            false,
            UpdateChannel::Development,
            Err(NO_PUBLIC_RELEASE_MESSAGE.to_owned()),
        );
        assert!(!dropped);
        assert_eq!(
            app.model.status,
            update_check_error_status(UpdateChannel::Development, NO_PUBLIC_RELEASE_MESSAGE)
        );
    }

    #[test]
    fn stable_channel_ignores_the_release_commit() {
        // A stable release's identity is its tag; whatever commit it points at
        // must not change the verdict.
        let up_to_date = release(UpdateChannel::Stable, env!("CARGO_PKG_VERSION"), "deadbeef");
        assert!(!is_update_available(&up_to_date));
    }

    #[test]
    fn development_channel_is_current_only_when_the_commit_matches() {
        // The development release always carries the `dev` tag, so a version
        // comparison would call every build current — the commit is the only
        // thing that separates one from the next.
        let matching = release(UpdateChannel::Development, "dev", BABOON_BUILD_COMMIT);
        assert_eq!(
            is_update_available(&matching),
            BABOON_BUILD_COMMIT.is_empty(),
            "a development release built from this very commit is not an update"
        );

        let different = release(
            UpdateChannel::Development,
            "dev",
            "0123456789abcdef0123456789abcdef01234567",
        );
        assert!(is_update_available(&different));
    }

    #[test]
    fn an_unknown_build_commit_never_counts_as_current() {
        assert!(!is_same_commit("", "0123456"));
        assert!(!is_same_commit("0123456", ""));
        assert!(!is_same_commit("", ""));
        assert!(is_same_commit("0123ABC", "0123abc"));
    }

    #[test]
    fn development_status_names_the_offered_commit_and_the_running_one() {
        let offered = "0123456789abcdef0123456789abcdef01234567";
        let status = update_check_status(&release(UpdateChannel::Development, "dev", offered));
        assert!(status.contains("0123456"), "{status}");
        assert!(
            !status.contains(offered),
            "the full hash is too long for a status line: {status}"
        );
        // The release is reached through the status bar's link, so repeating the
        // URL in prose would only duplicate it.
        assert!(!status.contains("http"), "{status}");
    }

    #[test]
    fn a_missing_release_reads_differently_per_channel() {
        let stable = update_check_error_status(UpdateChannel::Stable, NO_PUBLIC_RELEASE_MESSAGE);
        let development =
            update_check_error_status(UpdateChannel::Development, NO_PUBLIC_RELEASE_MESSAGE);
        assert_ne!(stable, development);
        assert!(development.contains("development"), "{development}");
        // The sentinel is internal plumbing and must never reach the status line.
        assert!(!stable.contains(NO_PUBLIC_RELEASE_MESSAGE));
        assert!(!development.contains(NO_PUBLIC_RELEASE_MESSAGE));

        let failure = update_check_error_status(UpdateChannel::Stable, "connection refused");
        assert_eq!(failure, "Update check failed: connection refused");
    }

    #[test]
    fn a_modified_working_tree_is_not_an_update_over_the_commit_it_sits_on() {
        // Otherwise every launch of every local build announces an update.
        assert!(is_same_commit("0123456789abcdef-dirty", "0123456789abcdef"));
        assert!(is_same_commit("0123456789abcdef", "0123456789abcdef-dirty"));
        // A dirty build on an older commit really is behind, and still says so.
        assert!(!is_same_commit(
            "0123456789abcdef-dirty",
            "fedcba9876543210"
        ));
    }

    #[test]
    fn short_commit_abbreviates_hashes_and_keeps_the_dirty_marker() {
        assert_eq!(short_commit("0123456789abcdef"), "0123456");
        assert_eq!(short_commit("0123456789abcdef-dirty"), "0123456-dirty");
        assert_eq!(short_commit(""), "");
        assert_eq!(short_commit("main"), "main");
    }

    /// What the PowerShell fetch on Windows prints, one value per line, read back
    /// into a result. Compiled everywhere so it is tested everywhere.
    #[test]
    fn the_powershell_release_lines_parse_into_a_result() {
        let parse = |stdout: &str, stderr: &str, success: bool| {
            parse_latest_release_lines(
                UpdateChannel::Development,
                stdout.as_bytes(),
                stderr.as_bytes(),
                success,
            )
        };
        let result = parse(
            "\r\nv0.3.0\r\nhttps://github.com/example/releases/tag/v0.3.0\r\n0123456789abcdef0123456789abcdef01234567\r\n",
            "",
            true,
        )
        .expect("parsed");
        assert_eq!(result.latest_tag, "v0.3.0");
        assert_eq!(
            result.release_url,
            "https://github.com/example/releases/tag/v0.3.0"
        );
        assert_eq!(result.commit, "0123456789abcdef0123456789abcdef01234567");
        assert!(matches!(result.channel, UpdateChannel::Development));

        // No URL or commit: the releases page, and no commit.
        let bare = parse("dev\n", "", true).expect("parsed");
        assert_eq!(bare.release_url, BABOON_RELEASES_URL);
        assert_eq!(bare.commit, "");

        assert_eq!(
            parse("__BABOON_NO_PUBLIC_RELEASE__\n", "", true).unwrap_err(),
            NO_PUBLIC_RELEASE_MESSAGE
        );
        assert!(parse("\n\n", "", true).is_err(), "no tag");
        assert_eq!(
            parse("v9.9.9\n", "  The remote name could not be resolved  ", false).unwrap_err(),
            "The remote name could not be resolved"
        );
        assert_eq!(
            parse("", "", false).unwrap_err(),
            "command exited without an error message"
        );
    }
}
