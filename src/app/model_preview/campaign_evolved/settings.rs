//! What the page sets of a Campaign Evolved model.

/// The page's Campaign Evolved settings.
#[derive(Clone, Copy, Debug)]
pub(in crate::app) struct CampaignEvolvedState {
    /// Decode the full-resolution **Nanite** geometry for static mesh pieces
    /// instead of the coarse LOD fallback. On by default for faithful
    /// previews; users can disable it for unusually heavy models.
    pub(in crate::app) high_detail: bool,
}

impl Default for CampaignEvolvedState {
    fn default() -> Self {
        Self { high_detail: true }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_evolved_preview_defaults_to_full_detail() {
        assert!(CampaignEvolvedState::default().high_detail);
    }
}
