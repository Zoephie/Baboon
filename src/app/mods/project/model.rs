//! The `Model` side of a kit's project: what is stashed and where a project
//! entry lives.

use super::*;
use crate::app::model_preview::load::job::{JobKind, LoadJob, drop_off_thread};

impl Model {
    /// The payload the container entry at `key` is served from, or `None` for
    /// an entry that is not in a mounted container or cannot be read.
    pub(super) fn container_payload_for_key(&self, kit: usize, key: &str) -> Option<Vec<u8>> {
        let entry = self.entry_for_key_in(kit, key)?;
        let TagEntryLocation::Container {
            container,
            rel_path,
        } = &entry.location
        else {
            return None;
        };
        let source = self.kits.get(kit)?.source.as_ref()?;
        let TagSource::IoStoreContainerSet { containers, .. } = &source.source else {
            return None;
        };
        containers.get(*container)?.archive.read(rel_path).ok()
    }
}

/// What adopting one stashed new tag came to.
pub(super) enum OverlayAdoption {
    Ready(TagEntry, Box<TagFile>),
    /// The source it is read against has not loaded, or a worker is still
    /// parsing its bytes.
    NotYet,
    /// It cannot be placed, and trying again will not change that.
    Failed(String),
}

/// This kit's Campaign Evolved recovery/project database, and project contents
/// staged until its source finishes mounting.
#[derive(Default)]
pub(in crate::app) struct KitProject {
    /// This kit's Campaign Evolved recovery/project database, if its source
    /// has one. Per kit because a project belongs to a source — two Campaign
    /// Evolved kits are two projects, and one application-wide slot would let
    /// either checkpoint over the other's tags.
    pub(in crate::app) active: Option<ActiveCampaignProject>,
    /// Project contents staged until this kit's source finishes mounting.
    pub(in crate::app) pending: Option<PendingCampaignProject>,
    /// A project open that has begun and cannot go on yet. The recovery file
    /// is not adopted while there is one.
    pub(in crate::app) held_open: Option<HeldOpen>,
    pub(super) stash: StashReads,
}

/// What a project open is held for.
pub(in crate::app) enum HeldOpen {
    /// Its stashed tags are being parsed; it goes on by itself.
    Reading(PendingCampaignProject),
    /// The user: the recovery file holds stashed edits the project lacks.
    Asking(HeldProjectOpen),
}

impl KitProject {
    /// What goes along when this kit mounts a source: the project staged for
    /// it, with the tags of it that are being parsed already.
    pub(in crate::app) fn for_next_source(&mut self) -> Self {
        let pending = self.pending.take();
        let stash = match &pending {
            Some(_) => StashReads {
                jobs: std::mem::take(&mut self.stash.jobs),
                parsed: std::mem::take(&mut self.stash.parsed),
                ..StashReads::default()
            },
            None => StashReads::default(),
        };
        Self { active: None, pending, held_open: None, stash }
    }

    /// The source a project was staged for did not load.
    pub(in crate::app) fn forget_pending(&mut self) {
        self.pending = None;
    }

    /// Whether something still opens stashed tags by itself: a project on its
    /// way in, a tab, a new tag for the browser.
    fn waits_for_stash(&self) -> bool {
        self.pending.is_some()
            || self.held_open.is_some()
            || self.stash.gathering
            || !self.stash.tabs.is_empty()
            || self.active.as_ref().is_some_and(|project| !project.pending_new_overlays.is_empty())
    }
}

type StashDigest = [u8; 32];
type ParsedStash = Result<TagFile, String>;

/// Stashed tags on their way from a project's bytes to documents.
///
/// A stashed tag is a whole tag, at worst a 105 MiB animation graph, and
/// restoring a workspace opens every one that had a tab: a worker parses them
/// ahead of the documents. Whoever needs one that is not here parses it itself
/// ([`Self::tag`]), so nothing depends on the worker having been asked.
#[derive(Default)]
pub(super) struct StashReads {
    jobs: Vec<StashJob>,
    /// By the digest of its bytes, kept until nothing waits any more.
    parsed: HashMap<StashDigest, ParsedStash>,
    tabs: Vec<WaitingTab>,
    /// A restore is opening its tabs: they wait together for one job
    /// ([`Baboon::open_restored_tabs`]).
    gathering: bool,
}

struct StashJob {
    digests: Vec<StashDigest>,
    job: LoadJob<Vec<(StashDigest, ParsedStash)>>,
}

/// An open tab whose document is a stashed tag being parsed. Its key is in
/// `Kit::loading_tags` like that of any tag being read.
struct WaitingTab {
    key: String,
    digest: StashDigest,
    /// `Kit::tag_load_epoch` when it began to wait.
    epoch: u64,
}

impl StashReads {
    /// Start parsing those of `overlays` that are neither parsed nor on their
    /// way.
    pub(super) fn read<'a>(&mut self, overlays: impl IntoIterator<Item = &'a CampaignProjectOverlay>, ctx: &egui::Context) {
        let mut asked: BTreeMap<StashDigest, Arc<Vec<u8>>> = BTreeMap::new();
        for overlay in overlays {
            if !self.parsed.contains_key(&overlay.digest) && !self.is_reading(&overlay.digest) {
                asked.insert(overlay.digest, overlay.bytes.clone());
            }
        }
        if asked.is_empty() {
            return;
        }
        let digests = asked.keys().copied().collect();
        let job = LoadJob::start(ctx, JobKind::Small, true, move |cx| {
            let mut parsed = Vec::with_capacity(asked.len());
            for (digest, bytes) in asked {
                cx.cancel.check()?;
                parsed.push((digest, parse_stashed(bytes)));
            }
            Ok(parsed)
        });
        self.jobs.push(StashJob { digests, job });
    }

    fn is_reading(&self, digest: &StashDigest) -> bool {
        self.jobs.iter().any(|job| job.digests.contains(digest))
    }

    /// Whether any of `overlays` is being parsed right now.
    pub(super) fn is_reading_any<'a>(&self, overlays: impl IntoIterator<Item = &'a CampaignProjectOverlay>) -> bool {
        !self.jobs.is_empty() && overlays.into_iter().any(|overlay| self.is_reading(&overlay.digest))
    }

    /// The stashed tag itself: the worker's, or parsed here when none was
    /// asked. A copy of its own; the two share their blocks.
    pub(super) fn tag(&self, overlay: &CampaignProjectOverlay) -> ParsedStash {
        match self.parsed.get(&overlay.digest) {
            Some(parsed) => parsed.clone(),
            None => parse_stashed(Arc::clone(&overlay.bytes)),
        }
    }

    pub(super) fn gathering_tabs(&self) -> bool {
        self.gathering
    }

    /// Record the tab waiting for an overlay if it has not been parsed.
    pub(super) fn wait_for(&mut self, key: &str, overlay: &CampaignProjectOverlay, epoch: u64) -> bool {
        if self.parsed.contains_key(&overlay.digest) {
            return false;
        }
        self.tabs.retain(|tab| tab.key != key);
        self.tabs.push(WaitingTab { key: key.to_owned(), digest: overlay.digest, epoch });
        true
    }

    /// Take in what the workers have parsed. Returns whether anything landed.
    fn poll(&mut self) -> bool {
        let parsed = &mut self.parsed;
        let before = self.jobs.len();
        self.jobs.retain_mut(|job| match job.job.poll() {
            None => true,
            Some(Ok(result)) => {
                parsed.extend(result);
                false
            }
            Some(Err(error)) => {
                let why = error.to_string();
                parsed.extend(job.digests.iter().map(|&digest| (digest, Err(why.clone()))));
                false
            }
        });
        self.jobs.len() < before
    }
}

fn parse_stashed(bytes: Arc<Vec<u8>>) -> ParsedStash {
    TagFile::read_from_shared(bytes).map_err(|error| error.to_string())
}

/// The stashed tags opening `snapshot` makes documents of at once: every new
/// tag, and those with a tab.
pub(super) fn overlays_opened_with(snapshot: &CampaignProjectSnapshot) -> impl Iterator<Item = &CampaignProjectOverlay> {
    let tabs: HashSet<&str> = snapshot.tabs.iter().map(|tab| tab.identity.as_str()).collect();
    snapshot
        .overlays
        .values()
        .filter(move |overlay| overlay.kind == CampaignProjectTagKind::New || tabs.contains(overlay.identity.as_str()))
}

impl Baboon {
    /// Start parsing the new tags `kit`'s project still has to put back into
    /// the browser.
    pub(super) fn read_new_overlays(&mut self, kit: usize, ctx: &egui::Context) {
        let KitProject { active, stash, .. } = &mut self.model.kits[kit].project;
        if let Some(project) = active {
            stash.read(&project.pending_new_overlays, ctx);
        }
    }

    /// Open tabs of `kit` through `open`: a stashed tag it opens is parsed on
    /// a worker, all of them in one job, and its tab shows as loading until
    /// then.
    pub(in crate::app) fn open_restored_tabs(&mut self, kit: usize, ctx: &egui::Context, open: impl FnOnce(&mut Self)) {
        let id = self.model.kits[kit].id;
        self.model.kits[kit].project.stash.gathering = true;
        open(self);
        let Some(kit) = self.model.kit_index(id) else { return };
        let KitProject { active, stash, .. } = &mut self.model.kits[kit].project;
        stash.gathering = false;
        let waiting: HashSet<StashDigest> = stash.tabs.iter().map(|tab| tab.digest).collect();
        if let Some(project) = active {
            stash.read(project.overlays.values().filter(|overlay| waiting.contains(&overlay.digest)), ctx);
        }
    }

    /// Take in the stashed tags that workers have parsed: give each waiting
    /// tab its document, go on with a project open that waited for them, and
    /// let go of what nobody took. Once per frame; a kit with none costs a
    /// look at two empty lists.
    pub(in crate::app) fn poll_stash_reads(&mut self, ctx: &egui::Context) {
        for kit in 0..self.model.kits.len() {
            let project = &mut self.model.kits[kit].project;
            if project.stash.jobs.is_empty() && project.stash.parsed.is_empty() {
                continue;
            }
            if project.stash.poll() {
                self.fill_waiting_tabs(kit, ctx);
                self.go_on_with_held_open(kit, ctx);
            }
            let project = &mut self.model.kits[kit].project;
            if !project.waits_for_stash() {
                project.stash.jobs.clear();
                // Small: the documents made from these share their blocks.
                drop_off_thread(std::mem::take(&mut project.stash.parsed), 0);
            }
        }
    }

    /// The workspace's tabs are about to be replaced: none of them waits for a
    /// stashed tag any more, and a tag not parsed by now is parsed by whoever
    /// opens it.
    pub(super) fn stop_stash_reads(&mut self, kit: usize) {
        let state = &mut self.model.kits[kit];
        state.project.stash.jobs.clear();
        for tab in std::mem::take(&mut state.project.stash.tabs) {
            state.loading_tags.remove(&tab.key);
        }
    }

    fn fill_waiting_tabs(&mut self, kit: usize, ctx: &egui::Context) {
        let stash = &mut self.model.kits[kit].project.stash;
        let tabs = std::mem::take(&mut stash.tabs);
        let (waiting, landed): (Vec<_>, Vec<_>) = tabs.into_iter().partition(|tab| stash.is_reading(&tab.digest));
        stash.tabs = waiting;
        for WaitingTab { key, epoch, .. } in landed {
            let state = &mut self.model.kits[kit];
            // Closed meanwhile, or asked for again under another epoch.
            if state.tag_load_epoch != epoch || state.disk.has_tag_load(&key)
                || !state.loading_tags.remove(&key) || !state.document_is_wanted(&key)
            {
                continue;
            }
            // Its stash may be gone by now, or not parse: then the tag opens
            // as the game ships it, as it would from the browser.
            if !self.load_campaign_overlay_for_key(kit, &key) {
                let _ = self.load_tag_in(kit, key, ctx, false);
            }
        }
    }

    fn go_on_with_held_open(&mut self, kit: usize, ctx: &egui::Context) {
        let project = &mut self.model.kits[kit].project;
        match project.held_open.take() {
            Some(HeldOpen::Reading(pending)) => {
                project.pending = Some(pending);
                let now = ctx.input(|input| input.time);
                self.apply_pending_campaign_project(kit, now, ctx);
            }
            held => project.held_open = held,
        }
    }
}

impl Model {
    pub(in crate::app) fn current_source_is_campaign_project_capable(&self, kit: usize) -> bool {
        self.kits[kit]
            .source
            .as_ref()
            .is_some_and(|source| source.source.is_container_set())
    }

    /// Whether this kit's project has bytes stashed for `key` — that is, whether
    /// discarding the document would also delete something from disk.
    /// Where else a Campaign Evolved install might be, for a project whose
    /// recorded source is not on this machine: the configured kit and every
    /// Campaign Evolved profile (the configured paths alone are empty after a
    /// restart, since only profiles are saved), then the root of any Campaign
    /// Evolved workspace already open.
    pub(in crate::app) fn campaign_source_candidates(&self) -> Vec<PathBuf> {
        let game = GameId::CampaignEvolved;
        let mut candidates: Vec<PathBuf> = crate::app::kits::configured_kit_roots(&self.prefs)
            .into_iter()
            .filter(|(kit_game, _)| *kit_game == game)
            .map(|(_, root)| root)
            .collect();
        candidates.extend(
            self.prefs
                .custom_editing_kit_profiles
                .iter()
                .filter(|profile| profile.game == game)
                .map(|profile| profile.root.clone()),
        );
        candidates.extend(self.kits.iter().filter_map(|kit| {
            let source = kit.source.as_ref()?;
            source.source.is_container_set()
                .then(|| source.source.root_path().to_path_buf())
        }));
        candidates.dedup();
        candidates
    }

    pub(in crate::app) fn tag_has_stashed_overlay(&self, kit: usize, key: &str) -> bool {
        let Some(entry) = self.entry_for_key_in(kit, key) else {
            return false;
        };
        let Some((identity, ..)) = campaign_entry_project_parts(entry) else {
            return false;
        };
        self.kits[kit]
            .project.active
            .as_ref()
            .is_some_and(|project| project.overlays.contains_key(&identity))
    }

    /// Whether this kit has stashed tags, and how many of its documents are
    /// unsaved: what decides whether "Clear All Unsaved Modifications" is
    /// offered. Allocates nothing, since the toolbar asks every frame; the
    /// sorted list itself ([`Self::stashed_campaign_tags`]) is built only when
    /// the button is clicked.
    pub(in crate::app) fn clearable_modifications(&self, kit: usize) -> (bool, usize) {
        let stashed = self.kits[kit]
            .project
            .active
            .as_ref()
            .is_some_and(|project| !project.overlays.is_empty());
        let unsaved = self.kits[kit]
            .parsed_tags
            .values()
            .filter(|document| document.dirty.is_set())
            .count();
        (stashed, unsaved)
    }

    /// The tags this kit currently has stashed, as logical paths (tag paths
    /// without an extension), sorted.
    pub(in crate::app) fn stashed_campaign_tags(&self, kit: usize) -> Vec<String> {
        let Some(project) = self.kits[kit].project.active.as_ref() else {
            return Vec::new();
        };
        let mut paths: Vec<String> = project
            .overlays
            .values()
            .map(|overlay| overlay.logical_path.clone())
            .collect();
        paths.sort();
        paths
    }

    pub(in crate::app) fn campaign_entry_for_identity(
        &self,
        kit: usize,
        identity: &str,
    ) -> Option<TagEntry> {
        let source = self.kits[kit].source.as_ref()?;
        // The identity is `<group as 8 hex digits>:<logical path>`. Parsed once,
        // so the scan skips every tag of another group before it builds a
        // string for it: this runs once per overlay, over the whole entry set.
        let (group, path) = identity.split_once(':')?;
        let group = u32::from_str_radix(group, 16).ok()?;
        let entries = || {
            source
                .entries
                .iter()
                .chain(source.all_entries.iter())
                .filter(move |entry| entry.group_tag == group)
        };
        if let Some(entry) = entries().find(|entry| {
            matches!(
                entry.location,
                TagEntryLocation::Container { .. } | TagEntryLocation::NewContainer { .. }
            ) && logical_path_from_display(&entry.display_path) == path
        }) {
            return Some(entry.clone());
        }
        // An identity recorded before dotted names were displayed whole. Taken
        // only when exactly one tag had it, since the old form could collide.
        let mut legacy = entries()
            .filter(|entry| legacy_campaign_identity(entry).as_deref() == Some(identity));
        let entry = legacy.next()?;
        legacy
            .all(|other| other.key == entry.key)
            .then(|| entry.clone())
    }

    /// Rebuild the browser entry for a stashed new tag, and parse its bytes.
    ///
    /// `NotYet` while the source it is read against has not loaded or its
    /// bytes are being parsed, so the tag stays queued and is tried again;
    /// `Failed` with the reason when the group
    /// name, the template container or the parse fails for good, which takes it
    /// out of the retry queue. Shared by both restore paths -- the
    /// recovery file adopted at mount and `File > Open Baboon Project` -- because
    /// the entry a new tag is registered under decides whether it resolves at
    /// export, and two copies of that derivation is how one path came to build it
    /// and the other not to.
    pub(super) fn new_overlay_entry(&self, kit: usize, overlay: &CampaignProjectOverlay) -> OverlayAdoption {
        // The names and the template come off the source: before it has
        // loaded, this is a "not yet" rather than a "no".
        if self.kits[kit].source.is_none() {
            return OverlayAdoption::NotYet;
        }
        let Some(group_name) = self.kits[kit]
            .names
            .name_for(overlay.group_tag)
            .map(str::to_owned)
        else {
            return OverlayAdoption::Failed(format!(
                "its group {} is not one this game's definitions know",
                format_group_tag(overlay.group_tag)
            ));
        };
        // A stashed tag of a group the game ships none of has no donor to point
        // back at, and recovering it must not depend on finding one — otherwise
        // the tag survives the save and vanishes on reopen.
        let template = match &overlay.copied_from {
            // A copy is wrapped in its source's own `.uasset`, wherever this
            // mount put it. Without the source there is no wrapper that is
            // right for it, so it is not restored (`Failed`) rather than take
            // on a donor's bindings.
            Some(source) => match self
                .campaign_entry_for_identity(kit, source)
                .map(|entry| entry.location)
            {
                Some(TagEntryLocation::Container {
                    container,
                    rel_path,
                }) => match self.kits[kit].source.as_ref().and_then(|loaded| {
                    crate::app::tag_ops::new_tag::container_wrapper_path(
                        &loaded.source,
                        container,
                        &rel_path,
                    )
                }) {
                    Some((container, rel_path)) => NewContainerTemplate::Copy {
                        container,
                        rel_path,
                        source: source.clone(),
                    },
                    None => {
                        return OverlayAdoption::Failed(format!(
                            "{source}, the tag it was copied from, is not stored as a .ubulk"
                        ));
                    }
                },
                _ => {
                    return OverlayAdoption::Failed(format!(
                        "{source}, the tag it was copied from, is not in the mounted paks"
                    ));
                }
            },
            None => match crate::app::tag_ops::new_tag::new_container_template_for(
                self.find_container_template_in(kit, overlay.group_tag),
                &group_name,
            ) {
                Ok(template) => template,
                Err(error) => return OverlayAdoption::Failed(error),
            },
        };
        let stash = &self.kits[kit].project.stash;
        // Tried again once the worker has it.
        if stash.is_reading(&overlay.digest) {
            return OverlayAdoption::NotYet;
        }
        let tag = match stash.tag(overlay) {
            Ok(tag) => tag,
            Err(error) => {
                return OverlayAdoption::Failed(format!("its stashed bytes do not parse: {error}"));
            }
        };
        let extension = group_tag_to_extension(overlay.group_tag)
            .unwrap_or(group_name.as_str())
            .to_owned();
        let package = overlay
            .package
            .clone()
            .unwrap_or_else(|| crate::app::tag_ops::new_container_package(&overlay.logical_path, &group_name));
        OverlayAdoption::Ready(
            TagEntry {
                key: crate::core::tag_key::new_tag_entry_key(&package),
                display_path: format!("{}.{}", overlay.logical_path, extension),
                group_tag: overlay.group_tag,
                group_name: Some(crate::core::source::intern_group_name(&group_name)),
                location: TagEntryLocation::NewContainer {
                    template,
                    package,
                    group_tag: overlay.group_tag,
                },
            },
            Box::new(tag),
        )
    }
}

/// What [`Baboon::refresh_modified_tags`] compares between frames: the dirty
/// keys and stashed identities, in either order, and the generation.
pub(super) fn modified_signature<'a>(
    dirty: impl Iterator<Item = &'a str>,
    stashed: impl Iterator<Item = &'a str>,
    generation: u64,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut keys: Vec<&str> = dirty.chain(stashed).collect();
    keys.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    keys.hash(&mut hasher);
    generation.hash(&mut hasher);
    hasher.finish()
}
