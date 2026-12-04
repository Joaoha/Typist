//! Build-time brand profile.
//!
//! `TYPIST_BRAND` (`agent-purple` | `agentx`) is read at compile time with
//! `option_env!`. It selects the Agent System deployment the app talks to by
//! default and the name shown for it. The matching Tauri config overlay
//! (`tauri.agent-purple.conf.json` / `tauri.agentx.conf.json`) sets the
//! product name, identifier and icons; see `scripts/tauri-brand.ts`.
//!
//! `TYPIST_API_BASE` (also compile time) overrides the brand's default API
//! origin, e.g. for a staging deployment. An unbranded build has no default
//! server: the user enters the URL in Advanced settings.

/// Brand selected at build time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Brand {
    Unbranded,
    AgentPurple,
    AgentX,
}

impl Brand {
    pub fn from_id(id: Option<&str>) -> Brand {
        match id.map(str::trim) {
            Some("agent-purple") => Brand::AgentPurple,
            Some("agentx") => Brand::AgentX,
            _ => Brand::Unbranded,
        }
    }

    /// The brand this binary was built for.
    pub fn current() -> Brand {
        Brand::from_id(option_env!("TYPIST_BRAND"))
    }

    /// Name of the Agent System deployment as shown to users ("for Agent X",
    /// "Send this meeting to Agent X?"). Display only: product names,
    /// identifiers and bundle config keep their own spelling.
    pub fn server_name(self) -> Option<&'static str> {
        match self {
            Brand::Unbranded => None,
            Brand::AgentPurple => Some("Agent Purple"),
            Brand::AgentX => Some("Agent X"),
        }
    }

    /// Public platform-host API origin of the brand's deployment.
    pub fn builtin_api_base(self) -> Option<&'static str> {
        match self {
            Brand::Unbranded => None,
            Brand::AgentPurple => Some("https://agent.bashai.io"),
            Brand::AgentX => Some("https://agentx.xenonapps.net"),
        }
    }
}

/// Default API base for `brand`, honouring a compile-time override.
pub fn resolve_default_api_base(brand: Brand, env_override: Option<&str>) -> Option<String> {
    match env_override.map(str::trim).filter(|s| !s.is_empty()) {
        Some(url) => Some(url.to_string()),
        None => brand.builtin_api_base().map(str::to_string),
    }
}

/// Default API base compiled into this binary, if any.
pub fn default_api_base() -> Option<String> {
    resolve_default_api_base(Brand::current(), option_env!("TYPIST_API_BASE"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brand_ids() {
        assert_eq!(Brand::from_id(Some("agent-purple")), Brand::AgentPurple);
        assert_eq!(Brand::from_id(Some(" agentx ")), Brand::AgentX);
        assert_eq!(Brand::from_id(Some("other")), Brand::Unbranded);
        assert_eq!(Brand::from_id(None), Brand::Unbranded);
    }

    #[test]
    fn unbranded_builds_have_no_default_server() {
        assert_eq!(resolve_default_api_base(Brand::Unbranded, None), None);
        assert_eq!(resolve_default_api_base(Brand::Unbranded, Some(" ")), None);
        assert_eq!(Brand::Unbranded.server_name(), None);
    }

    #[test]
    fn brands_have_defaults_and_overrides_win() {
        assert_eq!(
            resolve_default_api_base(Brand::AgentPurple, None).as_deref(),
            Some("https://agent.bashai.io")
        );
        assert_eq!(
            resolve_default_api_base(Brand::AgentX, None).as_deref(),
            Some("https://agentx.xenonapps.net")
        );
        assert_eq!(
            resolve_default_api_base(Brand::AgentX, Some("https://staging.example.com")).as_deref(),
            Some("https://staging.example.com")
        );
        assert_eq!(Brand::AgentPurple.server_name(), Some("Agent Purple"));
    }

    #[test]
    fn editions_are_shown_as_two_words() {
        assert_eq!(Brand::AgentPurple.server_name(), Some("Agent Purple"));
        assert_eq!(Brand::AgentX.server_name(), Some("Agent X"));
        // The build id keeps its own spelling.
        assert_eq!(Brand::from_id(Some("agentx")), Brand::AgentX);
    }
}
