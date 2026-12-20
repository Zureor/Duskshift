//! Update check: reads the latest GitHub release and decides what to offer.

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    /// The release's web page.
    pub page: String,
    /// The setup file, if the release has one.
    pub setup: Option<Asset>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Asset {
    pub url: String,
    pub size: u64,
}

#[derive(Debug, PartialEq)]
pub enum Offer {
    None,
    /// Installed copy: download and run the setup.
    Install(Release),
    /// Portable copy: open the release page.
    Page(Release),
}

/// Parses GitHub's `releases/latest` JSON.
pub fn parse_release(json: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let version = v["tag_name"].as_str()?.trim_start_matches('v').to_string();
    let page = v["html_url"].as_str()?.to_string();
    let name = format!("DuskShift-Setup-{version}.exe");
    let setup = v["assets"].as_array().and_then(|a| {
        a.iter().find(|x| x["name"] == name.as_str()).and_then(|x| {
            Some(Asset { url: x["browser_download_url"].as_str()?.to_string(), size: x["size"].as_u64()? })
        })
    });
    Some(Release { version, page, setup })
}

fn triple(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.split('.').map(|p| p.parse::<u32>().ok());
    let t = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(t)
}

/// `remote` is a later `major.minor.patch` than `local`; anything unparseable is not newer.
pub fn newer(remote: &str, local: &str) -> bool {
    matches!((triple(remote), triple(local)), (Some(r), Some(l)) if r > l)
}

pub fn offer(rel: Option<Release>, local: &str, skipped: Option<&str>, manual: bool, installed: bool) -> Offer {
    let Some(rel) = rel else { return Offer::None };
    if !newer(&rel.version, local) || (!manual && skipped == Some(rel.version.as_str())) {
        return Offer::None;
    }
    match (installed, rel.setup.is_some()) {
        (false, _) => Offer::Page(rel),
        (true, true) => Offer::Install(rel),
        (true, false) => Offer::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_compares_numbers() {
        assert!(newer("2.10.0", "2.9.0"));
        assert!(!newer("2.1.1", "2.1.1"));
        assert!(!newer("2.1.0", "2.1.1"));
        assert!(!newer("x", "2.1.1"));
        assert!(!newer("3.0", "2.1.1"));
    }

    const JSON: &str = r#"{"tag_name":"v2.2.0","html_url":"https://github.com/Zureor/Duskshift/releases/tag/v2.2.0",
        "assets":[{"name":"duskshift.exe","browser_download_url":"https://x/duskshift.exe","size":9},
                  {"name":"DuskShift-Setup-2.2.0.exe","browser_download_url":"https://x/setup.exe","size":1234}]}"#;

    #[test]
    fn parse_release_picks_the_setup_asset() {
        let r = parse_release(JSON).unwrap();
        assert_eq!(r.version, "2.2.0");
        assert_eq!(r.page, "https://github.com/Zureor/Duskshift/releases/tag/v2.2.0");
        assert_eq!(r.setup, Some(Asset { url: "https://x/setup.exe".into(), size: 1234 }));
        let bare = parse_release(r#"{"tag_name":"v2.2.0","html_url":"p","assets":[]}"#).unwrap();
        assert_eq!(bare.setup, None);
        assert_eq!(parse_release("not json"), None);
    }

    #[test]
    fn offer_rules() {
        let rel = || parse_release(JSON);
        let bare = || Some(Release { setup: None, ..rel().unwrap() });
        assert_eq!(offer(rel(), "2.1.1", Some("2.2.0"), false, true), Offer::None, "skipped, automatic");
        assert_eq!(offer(rel(), "2.1.1", Some("2.2.0"), true, true), Offer::Install(rel().unwrap()), "skipped, manual");
        assert_eq!(offer(rel(), "2.1.1", None, false, false), Offer::Page(rel().unwrap()), "portable");
        assert_eq!(offer(bare(), "2.1.1", None, false, false), Offer::Page(bare().unwrap()), "portable needs no asset");
        assert_eq!(offer(bare(), "2.1.1", None, true, true), Offer::None, "installed, no setup asset");
        assert_eq!(offer(rel(), "2.2.0", None, true, true), Offer::None, "not newer");
        assert_eq!(offer(None, "2.1.1", None, true, true), Offer::None, "no release");
    }
}
