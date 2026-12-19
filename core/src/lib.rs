use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr};

pub const DEFAULT_DESKTOP_WIDTH: u16 = 1366;
pub const DEFAULT_DESKTOP_HEIGHT: u16 = 768;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Advanced {
    pub terminal: bool,
    pub show_after_login: bool,
    pub true_color: bool,
    pub lan_profile: bool,
    pub throughput_optimized: bool,
    pub avc444: bool,
    pub av1: bool,
    pub font_antialias: bool,
    pub audio_capture: bool,
    pub redirect_clipboard: bool,
    pub redirect_printers: bool,
    pub redirect_smart_cards: bool,
    pub redirect_drives: bool,
    pub scale_percent: u16,
    pub color_depth: u8,
}

impl Default for Advanced {
    fn default() -> Self {
        Self {
            terminal: false,
            show_after_login: false,
            true_color: false,
            lan_profile: false,
            throughput_optimized: false,
            avc444: false,
            av1: false,
            font_antialias: false,
            audio_capture: false,
            redirect_clipboard: true,
            redirect_printers: false,
            redirect_smart_cards: false,
            redirect_drives: true,
            scale_percent: 100,
            color_depth: 32,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    Windows,
    Rdpc,
    Activex,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    #[serde(default)]
    pub group_id: Option<String>,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub domain: String,
    pub width: Option<u16>,
    pub height: Option<u16>,
    pub fullscreen: bool,
    pub multimon: bool,
    pub engine: Engine,
    pub advanced: Advanced,
}

pub fn valid_text(value: &str, max: usize) -> bool {
    value.chars().count() <= max && !value.chars().any(char::is_control)
}

pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 52
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn normalized_host(value: &str) -> Result<String, String> {
    let s = value.trim();
    if s.is_empty() || s.len() > 253 {
        return Err("请输入有效主机名或 IP。".into());
    }
    let ip = s
        .strip_prefix('[')
        .and_then(|t| t.strip_suffix(']'))
        .unwrap_or(s);
    if let Ok(addr) = ip.parse::<Ipv6Addr>() {
        return Ok(addr.to_string());
    }
    if let Ok(addr) = s.parse::<Ipv4Addr>() {
        return Ok(addr.to_string());
    }
    let dns = s.strip_suffix('.').unwrap_or(s);
    if !dns.is_empty()
        && dns.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.as_bytes()[0].is_ascii_alphanumeric()
                && label.as_bytes()[label.len() - 1].is_ascii_alphanumeric()
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return Ok(s.to_ascii_lowercase());
    }
    Err("只接受主机名、IPv4 或 IPv6；端口请填写在单独的字段。".into())
}

impl Profile {
    pub fn checked(mut self) -> Result<Self, String> {
        if !valid_id(&self.id) {
            return Err("连接 ID 无效。".into());
        }
        if self.group_id.as_deref().is_some_and(|id| !valid_id(id)) {
            return Err("分组 ID 无效。".into());
        }
        self.host = normalized_host(&self.host)?;
        self.name = self.name.trim().to_owned();
        self.user = self.user.trim().to_owned();
        self.domain = self.domain.trim().to_owned();
        if self.port == 0
            || self.name.is_empty()
            || !valid_text(&self.name, 80)
            || !valid_text(&self.user, 128)
            || !valid_text(&self.domain, 128)
            || self.domain.contains(['\\', '@'])
        {
            return Err("名称、端口、用户名或域名无效。".into());
        }
        if !self.domain.is_empty() && (self.user.is_empty() || self.user.contains(['\\', '@'])) {
            return Err("已填写域名时，用户名请填写不带域的账号。".into());
        }
        match (self.width, self.height) {
            (None, None) => {}
            (Some(w), Some(h)) if (1..=8192).contains(&w) && (1..=8192).contains(&h) => {}
            _ => return Err("宽和高须同时填写，范围均为 1–8192。".into()),
        }
        if !(100..=500).contains(&self.advanced.scale_percent) {
            return Err("缩放比例须为 100%–500%。".into());
        }
        if !matches!(self.advanced.color_depth, 15 | 16 | 24 | 32) {
            return Err("颜色深度须为 15、16、24 或 32 位。".into());
        }
        if self.engine == Engine::Rdpc && self.user.is_empty() {
            return Err("rdpc 模式需要用户名。".into());
        }
        if self.engine != Engine::Activex {
            self.fullscreen |= self.multimon;
        }
        Ok(self)
    }
    pub fn endpoint(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
    pub fn mstsc_file(&self) -> Result<String, String> {
        let p = self.clone().checked()?;
        let advanced = &p.advanced;
        let mut s = format!(
            "full address:s:{}\r\nscreen mode id:i:{}\r\nuse multimon:i:{}\r\n\
             authentication level:i:1\r\nenablecredsspsupport:i:1\r\nprompt for credentials:i:1\r\n\
             desktopwidth:i:{}\r\ndesktopheight:i:{}\r\nsession bpp:i:{}\r\ndesktopscalefactor:i:{}\r\n\
             redirectclipboard:i:{}\r\nredirectprinters:i:{}\r\nredirectsmartcards:i:{}\r\n\
             drivestoredirect:s:{}\r\nallow font smoothing:i:{}\r\naudiocapturemode:i:{}\r\n",
            p.endpoint(),
            if p.fullscreen { 2 } else { 1 },
            u8::from(p.multimon),
            p.width.unwrap_or(DEFAULT_DESKTOP_WIDTH),
            p.height.unwrap_or(DEFAULT_DESKTOP_HEIGHT),
            advanced.color_depth,
            advanced.scale_percent,
            u8::from(advanced.redirect_clipboard),
            u8::from(advanced.redirect_printers),
            u8::from(advanced.redirect_smart_cards),
            if advanced.redirect_drives { "*" } else { "" },
            u8::from(advanced.font_antialias),
            u8::from(advanced.audio_capture),
        );
        if !p.user.is_empty() {
            let user = if p.domain.is_empty() {
                p.user
            } else {
                format!("{}\\{}", p.domain, p.user)
            };
            s.push_str(&format!("username:s:{user}\r\n"));
        }
        Ok(s)
    }
    pub fn rdpc_args(&self) -> Result<Vec<String>, String> {
        let p = self.clone().checked()?;
        if p.user.is_empty() {
            return Err("rdpc 模式需要用户名。".into());
        }
        let mut v = vec![
            "--server".into(),
            p.host,
            "--port".into(),
            p.port.to_string(),
            "--user".into(),
            p.user,
            "--desktop-name".into(),
            p.name,
            "--password-stdin".into(),
        ];
        if !p.domain.is_empty() {
            v.extend(["--domain".into(), p.domain]);
        }
        if let (Some(w), Some(h)) = (p.width, p.height) {
            v.extend([
                "--width".into(),
                w.to_string(),
                "--height".into(),
                h.to_string(),
            ]);
        }
        for (on, flag) in [
            (p.fullscreen, "--fullscreen"),
            (p.multimon, "--multimon"),
            (p.advanced.terminal, "--terminal"),
            (p.advanced.show_after_login, "--show-after-login"),
            (p.advanced.true_color, "--true-color"),
            (p.advanced.lan_profile, "--lan-profile"),
            (p.advanced.throughput_optimized, "--throughput-optimized"),
            (p.advanced.avc444, "--avc444"),
            (p.advanced.av1, "--av1"),
            (p.advanced.font_antialias, "--font-antialias"),
            (p.advanced.audio_capture, "--audio-capture"),
        ] {
            if on {
                v.push(flag.into());
            }
        }
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p() -> Profile {
        Profile {
            id: "one".into(),
            group_id: None,
            name: "测试 桌面".into(),
            host: "OFFICE.local".into(),
            port: 3391,
            user: "alice".into(),
            domain: "office".into(),
            width: Some(1920),
            height: Some(1080),
            fullscreen: false,
            multimon: true,
            engine: Engine::Rdpc,
            advanced: Advanced::default(),
        }
    }
    #[test]
    fn group_ids_and_activex() {
        let engine = Engine::deserialize(serde::de::value::StrDeserializer::<
            serde::de::value::Error,
        >::new("activex"))
        .unwrap();
        assert_eq!(engine, Engine::Activex);

        let mut profile = p();
        profile.engine = engine;
        profile.group_id = Some("group-1".into());
        assert!(!profile.clone().checked().unwrap().fullscreen);
        profile.group_id = Some("bad_group".into());
        assert!(profile.checked().is_err());
        assert!(!valid_id(""));
        assert!(valid_id(&"a".repeat(52)));
        assert!(!valid_id(&"a".repeat(53)));
        assert!(p().checked().unwrap().fullscreen);
    }
    #[test]
    fn safe_host() {
        assert_eq!(normalized_host("[2001:db8::1]").unwrap(), "2001:db8::1");
        for s in [
            "host:3389",
            "r\nd:s:evil",
            "rdp://host",
            "-host",
            "bad_host",
            "host/path",
            "a..b",
            " foo bar ",
            "[host]",
        ] {
            assert!(normalized_host(s).is_err(), "{s}");
        }
    }
    #[test]
    fn mstsc_profile() {
        let mut p = p();
        p.host = "2001:db8::1".into();
        let x = p.mstsc_file().unwrap();
        assert!(x.contains("full address:s:[2001:db8::1]:3391\r\n"));
        assert!(x.contains("username:s:office\\alice\r\n"));
        assert!(x.contains("authentication level:i:1\r\n"));
        assert!(x.contains("screen mode id:i:2\r\n"));
        for line in [
            "desktopwidth:i:1920\r\n",
            "desktopheight:i:1080\r\n",
            "session bpp:i:32\r\n",
            "desktopscalefactor:i:100\r\n",
            "redirectclipboard:i:1\r\n",
            "redirectprinters:i:0\r\n",
            "redirectsmartcards:i:0\r\n",
            "drivestoredirect:s:*\r\n",
        ] {
            assert!(x.contains(line), "{line:?}");
        }
        assert!(!x.contains("password"));
    }
    #[test]
    fn mstsc_custom_options_with_default_resolution() {
        let mut profile = p();
        profile.width = None;
        profile.height = None;
        profile.advanced = Advanced {
            redirect_clipboard: false,
            redirect_printers: true,
            redirect_smart_cards: true,
            redirect_drives: false,
            scale_percent: 175,
            color_depth: 24,
            font_antialias: true,
            audio_capture: true,
            ..Advanced::default()
        };
        let rdp = profile.mstsc_file().unwrap();
        for line in [
            "desktopwidth:i:1366\r\n",
            "desktopheight:i:768\r\n",
            "session bpp:i:24\r\n",
            "desktopscalefactor:i:175\r\n",
            "redirectclipboard:i:0\r\n",
            "redirectprinters:i:1\r\n",
            "redirectsmartcards:i:1\r\n",
            "drivestoredirect:s:\r\n",
            "allow font smoothing:i:1\r\n",
            "audiocapturemode:i:1\r\n",
        ] {
            assert!(rdp.contains(line), "{line:?}");
        }
    }

    #[test]
    fn validates_color_depth_and_scale() {
        let mut profile = p();
        for depth in [15, 16, 24, 32] {
            profile.advanced.color_depth = depth;
            assert!(profile.clone().checked().is_ok());
        }
        profile.advanced.color_depth = 8;
        assert!(profile.clone().checked().is_err());
        profile.advanced.color_depth = 32;
        for (scale, valid) in [(99, false), (100, true), (500, true), (501, false)] {
            profile.advanced.scale_percent = scale;
            assert_eq!(profile.clone().checked().is_ok(), valid);
        }
    }
    #[test]
    fn rejects_injection_and_malformed_dimensions() {
        let mut bad = p();
        bad.user = "alice\r\nprompt for credentials:i:0".into();
        assert!(bad.mstsc_file().is_err());
        let mut bad = p();
        bad.height = None;
        assert!(bad.rdpc_args().is_err());
        let mut bad = p();
        bad.height = Some(8193);
        assert!(bad.checked().is_err());
        let mut bad = p();
        bad.port = 0;
        assert!(bad.checked().is_err());
    }
    #[test]
    fn exact_args_and_stdin_only() {
        let mut p = p();
        p.advanced.av1 = true;
        p.advanced.audio_capture = true;
        let args = p.rdpc_args().unwrap();
        assert_eq!(
            &args[..9],
            [
                "--server",
                "office.local",
                "--port",
                "3391",
                "--user",
                "alice",
                "--desktop-name",
                "测试 桌面",
                "--password-stdin"
            ]
        );
        for f in ["--av1", "--audio-capture", "--fullscreen", "--multimon"] {
            assert!(args.iter().any(|a| a == f));
        }
        assert!(!args.iter().any(|s| s == "--password"));
    }
}
