//! The well-known services the destination map groups sites into.
//! Ported from CellProxy 2ef3edc ServiceCatalog.swift: same entries, same order. The Mac's
//! split-routing extras (split names, community lists, `shared`) and its UI glyphs stay out.

use serde::Serialize;

/// One well-known service.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Service {
    pub id: &'static str,
    pub zh_name: Option<&'static str>,
    pub name: &'static str,
    pub monogram: &'static str,
    pub hex: u32,
    /// Registrable domains the map groups by.
    pub sites: &'static [&'static str],
    /// Only offered for split routing; never matched on the map.
    pub split_only: bool,
}

impl Service {
    /// The Chinese name when asked for it and one exists, otherwise the English name.
    pub fn display_name(&self, chinese: bool) -> &str {
        if chinese {
            self.zh_name.unwrap_or(self.name)
        } else {
            self.name
        }
    }
}

/// Top-level domains run by a brand, to the id of the service they belong to.
const BRAND_DOMAINS: &[(&str, &str)] = &[
    ("microsoft", "microsoft"),
    ("azure", "microsoft"),
    ("windows", "microsoft"),
    ("office", "microsoft"),
    ("xbox", "microsoft"),
    ("bing", "microsoft"),
    ("google", "google"),
    ("youtube", "youtube"),
    ("apple", "apple"),
];

/// The map's lookup: a registrable domain (or brand TLD) to its service; never a split-only one.
pub fn match_site(site: &str) -> Option<&'static Service> {
    if let Some(service) = SERVICES
        .iter()
        .find(|s| !s.split_only && s.sites.contains(&site))
    {
        return Some(service);
    }
    // Brands with their own top-level domain (static.microsoft, blog.google) count as that brand.
    let tld = site.rsplit('.').next()?;
    let (_, id) = BRAND_DOMAINS.iter().find(|(domain, _)| *domain == tld)?;
    SERVICES.iter().find(|s| s.id == *id)
}

pub const SERVICES: &[Service] = &[
    Service {
        id: "cellglide",
        zh_name: None,
        name: "CellGlide",
        monogram: "C",
        hex: 0x3B8BF5,
        sites: &["cellglide.com"],
        split_only: false,
    },
    Service {
        id: "uscardforum",
        zh_name: Some("美卡论坛"),
        name: "US Card Forum",
        monogram: "美",
        hex: 0x3F7493,
        sites: &["uscardforum.com"],
        split_only: false,
    },
    Service {
        id: "icloud",
        zh_name: None,
        name: "iCloud",
        monogram: "iC",
        hex: 0x3693F3,
        sites: &[
            "icloud.com",
            "icloud-content.com",
            "apple-cloudkit.com",
            "me.com",
        ],
        split_only: false,
    },
    Service {
        id: "apple",
        zh_name: None,
        name: "Apple",
        monogram: "A",
        hex: 0x6E6E73,
        sites: &[
            "apple.com",
            "mzstatic.com",
            "cdn-apple.com",
            "aaplimg.com",
            "apple-dns.net",
            "apple.news",
            "itunes.com",
        ],
        split_only: false,
    },
    Service {
        id: "appleupdates",
        zh_name: Some("App Store 与系统更新"),
        name: "App Store & Software Updates",
        monogram: "",
        hex: 0x0A84FF,
        sites: &[],
        split_only: true,
    },
    Service {
        id: "youtube",
        zh_name: None,
        name: "YouTube",
        monogram: "YT",
        hex: 0xFF0000,
        sites: &[
            "youtube.com",
            "googlevideo.com",
            "ytimg.com",
            "youtu.be",
            "youtube-nocookie.com",
        ],
        split_only: false,
    },
    Service {
        id: "google",
        zh_name: None,
        name: "Google",
        monogram: "G",
        hex: 0x4285F4,
        sites: &[
            "google.com",
            "googleapis.com",
            "gstatic.com",
            "googleusercontent.com",
            "gvt1.com",
            "gvt2.com",
            "ggpht.com",
            "google-analytics.com",
            "googletagmanager.com",
            "googlesyndication.com",
            "doubleclick.net",
            "app-measurement.com",
            "google.com.hk",
            "google.co.jp",
            "gmail.com",
            "android.com",
        ],
        split_only: false,
    },
    Service {
        id: "microsoft",
        zh_name: Some("微软"),
        name: "Microsoft",
        monogram: "MS",
        hex: 0x00A4EF,
        sites: &[
            "microsoft.com",
            "live.com",
            "office.com",
            "office.net",
            "office365.com",
            "msn.com",
            "bing.com",
            "windows.com",
            "windowsupdate.com",
            "microsoftonline.com",
            "sharepoint.com",
            "onedrive.com",
            "skype.com",
            "msftconnecttest.com",
            "azureedge.net",
        ],
        split_only: false,
    },
    Service {
        id: "oracle",
        zh_name: Some("甲骨文"),
        name: "Oracle",
        monogram: "ORA",
        hex: 0xC74634,
        sites: &[
            "oracle.com",
            "oraclecloud.com",
            "oracleinfinity.io",
            "java.com",
        ],
        split_only: false,
    },
    Service {
        id: "docusign",
        zh_name: None,
        name: "DocuSign",
        monogram: "DS",
        hex: 0x4C00FF,
        sites: &["docusign.com", "docusign.net"],
        split_only: false,
    },
    Service {
        id: "github",
        zh_name: None,
        name: "GitHub",
        monogram: "GH",
        hex: 0x181717,
        sites: &[
            "github.com",
            "githubusercontent.com",
            "githubassets.com",
            "github.io",
            "ghcr.io",
        ],
        split_only: false,
    },
    Service {
        id: "gitlab",
        zh_name: None,
        name: "GitLab",
        monogram: "GL",
        hex: 0xFC6D26,
        sites: &["gitlab.com", "gitlab.io", "gitlab-static.net"],
        split_only: false,
    },
    Service {
        id: "npm",
        zh_name: None,
        name: "npm",
        monogram: "npm",
        hex: 0xCB3837,
        sites: &["npmjs.com", "npmjs.org"],
        split_only: false,
    },
    Service {
        id: "meta",
        zh_name: None,
        name: "Meta",
        monogram: "M",
        hex: 0x0467DF,
        sites: &["meta.com", "meta.ai", "oculus.com", "oculuscdn.com"],
        split_only: false,
    },
    Service {
        id: "facebook",
        zh_name: None,
        name: "Facebook",
        monogram: "f",
        hex: 0x1877F2,
        sites: &[
            "facebook.com",
            "fbcdn.net",
            "facebook.net",
            "fb.com",
            "messenger.com",
        ],
        split_only: false,
    },
    Service {
        id: "threads",
        zh_name: None,
        name: "Threads",
        monogram: "@",
        hex: 0x000000,
        sites: &["threads.net", "threads.com"],
        split_only: false,
    },
    Service {
        id: "instagram",
        zh_name: None,
        name: "Instagram",
        monogram: "IG",
        hex: 0xE1306C,
        sites: &["instagram.com", "cdninstagram.com"],
        split_only: false,
    },
    Service {
        id: "whatsapp",
        zh_name: None,
        name: "WhatsApp",
        monogram: "W",
        hex: 0x25D366,
        sites: &["whatsapp.com", "whatsapp.net"],
        split_only: false,
    },
    Service {
        id: "x",
        zh_name: None,
        name: "X",
        monogram: "X",
        hex: 0x14171A,
        sites: &["x.com", "twitter.com", "twimg.com", "t.co"],
        split_only: false,
    },
    Service {
        id: "telegram",
        zh_name: None,
        name: "Telegram",
        monogram: "TG",
        hex: 0x229ED9,
        sites: &["telegram.org", "t.me", "telegram.me", "telesco.pe"],
        split_only: false,
    },
    Service {
        id: "netflix",
        zh_name: None,
        name: "Netflix",
        monogram: "N",
        hex: 0xE50914,
        sites: &[
            "netflix.com",
            "nflxvideo.net",
            "nflxso.net",
            "nflxext.com",
            "nflximg.net",
        ],
        split_only: false,
    },
    Service {
        id: "disney",
        zh_name: None,
        name: "Disney+",
        monogram: "D+",
        hex: 0x113CCF,
        sites: &[
            "disneyplus.com",
            "disney-plus.net",
            "bamgrid.com",
            "dssott.com",
            "disneystreaming.com",
        ],
        split_only: false,
    },
    Service {
        id: "spotify",
        zh_name: None,
        name: "Spotify",
        monogram: "S",
        hex: 0x1DB954,
        sites: &["spotify.com", "scdn.co", "spotifycdn.com"],
        split_only: false,
    },
    Service {
        id: "amazon",
        zh_name: Some("亚马逊"),
        name: "Amazon",
        monogram: "a",
        hex: 0xFF9900,
        sites: &[
            "amazon.com",
            "media-amazon.com",
            "primevideo.com",
            "amazon.co.jp",
            "ssl-images-amazon.com",
            "aiv-cdn.net",
        ],
        split_only: false,
    },
    Service {
        id: "homedepot",
        zh_name: None,
        name: "The Home Depot",
        monogram: "HD",
        hex: 0xF96302,
        sites: &["homedepot.com", "thdstatic.com"],
        split_only: false,
    },
    Service {
        id: "lowes",
        zh_name: None,
        name: "Lowe's",
        monogram: "L",
        hex: 0x012169,
        sites: &["lowes.com", "lowescdn.com"],
        split_only: false,
    },
    Service {
        id: "microcenter",
        zh_name: None,
        name: "Micro Center",
        monogram: "MC",
        hex: 0xC8102E,
        sites: &["microcenter.com"],
        split_only: false,
    },
    Service {
        id: "bestbuy",
        zh_name: None,
        name: "Best Buy",
        monogram: "BB",
        hex: 0x0046BE,
        sites: &["bestbuy.com", "bbystatic.com"],
        split_only: false,
    },
    Service {
        id: "walmart",
        zh_name: None,
        name: "Walmart",
        monogram: "W",
        hex: 0x0071CE,
        sites: &["walmart.com", "walmartimages.com"],
        split_only: false,
    },
    Service {
        id: "costco",
        zh_name: None,
        name: "Costco",
        monogram: "C",
        hex: 0xE31837,
        sites: &["costco.com"],
        split_only: false,
    },
    Service {
        id: "target",
        zh_name: None,
        name: "Target",
        monogram: "T",
        hex: 0xCC0000,
        sites: &["target.com", "targetimg1.com"],
        split_only: false,
    },
    Service {
        id: "ebay",
        zh_name: None,
        name: "eBay",
        monogram: "e",
        hex: 0xE53238,
        sites: &["ebay.com", "ebayimg.com", "ebaystatic.com"],
        split_only: false,
    },
    Service {
        id: "newegg",
        zh_name: None,
        name: "Newegg",
        monogram: "N",
        hex: 0xE05E00,
        sites: &["newegg.com", "neweggimages.com"],
        split_only: false,
    },
    Service {
        id: "etsy",
        zh_name: None,
        name: "Etsy",
        monogram: "E",
        hex: 0xF16521,
        sites: &["etsy.com", "etsystatic.com"],
        split_only: false,
    },
    Service {
        id: "slickdeals",
        zh_name: None,
        name: "Slickdeals",
        monogram: "SD",
        hex: 0x1E6DEB,
        sites: &["slickdeals.net", "slickdealscdn.com"],
        split_only: false,
    },
    Service {
        id: "ikea",
        zh_name: Some("宜家"),
        name: "IKEA",
        monogram: "IK",
        hex: 0x0058A3,
        sites: &["ikea.com"],
        split_only: false,
    },
    Service {
        id: "paypal",
        zh_name: None,
        name: "PayPal",
        monogram: "P",
        hex: 0x003087,
        sites: &["paypal.com", "paypalobjects.com"],
        split_only: false,
    },
    Service {
        id: "uber",
        zh_name: None,
        name: "Uber",
        monogram: "U",
        hex: 0x000000,
        sites: &["uber.com", "ubereats.com"],
        split_only: false,
    },
    Service {
        id: "lyft",
        zh_name: None,
        name: "Lyft",
        monogram: "L",
        hex: 0xFF00BF,
        sites: &["lyft.com"],
        split_only: false,
    },
    Service {
        id: "doordash",
        zh_name: None,
        name: "DoorDash",
        monogram: "DD",
        hex: 0xFF3008,
        sites: &["doordash.com"],
        split_only: false,
    },
    Service {
        id: "instacart",
        zh_name: None,
        name: "Instacart",
        monogram: "IC",
        hex: 0x43B02A,
        sites: &["instacart.com", "instacartassets.com"],
        split_only: false,
    },
    Service {
        id: "airbnb",
        zh_name: Some("爱彼迎"),
        name: "Airbnb",
        monogram: "A",
        hex: 0xFF5A5F,
        sites: &["airbnb.com", "muscache.com"],
        split_only: false,
    },
    Service {
        id: "pinterest",
        zh_name: None,
        name: "Pinterest",
        monogram: "P",
        hex: 0xBD081C,
        sites: &["pinterest.com", "pinimg.com"],
        split_only: false,
    },
    Service {
        id: "twitch",
        zh_name: None,
        name: "Twitch",
        monogram: "T",
        hex: 0x9146FF,
        sites: &["twitch.tv", "ttvnw.net", "jtvnw.net"],
        split_only: false,
    },
    Service {
        id: "venmo",
        zh_name: None,
        name: "Venmo",
        monogram: "V",
        hex: 0x008CFF,
        sites: &["venmo.com"],
        split_only: false,
    },
    Service {
        id: "yelp",
        zh_name: None,
        name: "Yelp",
        monogram: "Y",
        hex: 0xFF1A1A,
        sites: &["yelp.com", "yelpcdn.com"],
        split_only: false,
    },
    Service {
        id: "zillow",
        zh_name: None,
        name: "Zillow",
        monogram: "Z",
        hex: 0x006AFF,
        sites: &["zillow.com", "zillowstatic.com"],
        split_only: false,
    },
    Service {
        id: "cnn",
        zh_name: None,
        name: "CNN",
        monogram: "CNN",
        hex: 0xCC0000,
        sites: &["cnn.com"],
        split_only: false,
    },
    Service {
        id: "chase",
        zh_name: None,
        name: "Chase",
        monogram: "C",
        hex: 0x117ACA,
        sites: &["chase.com"],
        split_only: false,
    },
    Service {
        id: "bankofamerica",
        zh_name: None,
        name: "Bank of America",
        monogram: "BA",
        hex: 0x012169,
        sites: &["bankofamerica.com"],
        split_only: false,
    },
    Service {
        id: "wellsfargo",
        zh_name: None,
        name: "Wells Fargo",
        monogram: "WF",
        hex: 0xD71E28,
        sites: &["wellsfargo.com", "wellsfargomedia.com"],
        split_only: false,
    },
    Service {
        id: "americanexpress",
        zh_name: None,
        name: "American Express",
        monogram: "AX",
        hex: 0x2E77BC,
        sites: &["americanexpress.com", "aexp-static.com"],
        split_only: false,
    },
    Service {
        id: "openai",
        zh_name: None,
        name: "ChatGPT",
        monogram: "AI",
        hex: 0x10A37F,
        sites: &[
            "openai.com",
            "chatgpt.com",
            "oaiusercontent.com",
            "oaistatic.com",
        ],
        split_only: false,
    },
    Service {
        id: "claude",
        zh_name: None,
        name: "Claude",
        monogram: "C",
        hex: 0xD97757,
        sites: &["claude.ai", "anthropic.com", "claude.com"],
        split_only: false,
    },
    Service {
        id: "grok",
        zh_name: None,
        name: "Grok",
        monogram: "G",
        hex: 0x000000,
        sites: &["grok.com", "x.ai"],
        split_only: false,
    },
    Service {
        id: "cursor",
        zh_name: None,
        name: "Cursor",
        monogram: "Cu",
        hex: 0x000000,
        sites: &["cursor.com", "cursor.sh", "cursorapi.com"],
        split_only: false,
    },
    Service {
        id: "tailscale",
        zh_name: None,
        name: "Tailscale",
        monogram: "TS",
        hex: 0x242424,
        sites: &["tailscale.com", "tailscale.io", "ts.net"],
        split_only: false,
    },
    Service {
        id: "firefox",
        zh_name: None,
        name: "Firefox",
        monogram: "Fx",
        hex: 0xFF7139,
        sites: &["firefox.com", "firefoxusercontent.com"],
        split_only: false,
    },
    Service {
        id: "mozilla",
        zh_name: None,
        name: "Mozilla",
        monogram: "moz",
        hex: 0x161616,
        sites: &[
            "mozilla.org",
            "mozilla.com",
            "mozilla.net",
            "mozaws.net",
            "mozgcp.net",
        ],
        split_only: false,
    },
    Service {
        id: "thunderbird",
        zh_name: None,
        name: "Thunderbird",
        monogram: "TB",
        hex: 0x0A84FF,
        sites: &["thunderbird.net"],
        split_only: false,
    },
    Service {
        id: "opera",
        zh_name: None,
        name: "Opera",
        monogram: "O",
        hex: 0xFF1B2D,
        sites: &["opera.com", "opera-api.com", "operacdn.com", "operagx.gg"],
        split_only: false,
    },
    Service {
        id: "ubuntu",
        zh_name: None,
        name: "Ubuntu",
        monogram: "U",
        hex: 0xE95420,
        sites: &[
            "ubuntu.com",
            "canonical.com",
            "launchpad.net",
            "launchpadcontent.net",
            "snapcraft.io",
            "snapcraftcontent.com",
        ],
        split_only: false,
    },
    Service {
        id: "unpkg",
        zh_name: None,
        name: "unpkg",
        monogram: "un",
        hex: 0x000000,
        sites: &["unpkg.com"],
        split_only: false,
    },
    Service {
        id: "yahoo",
        zh_name: None,
        name: "Yahoo",
        monogram: "Y!",
        hex: 0x6001D2,
        sites: &["yahoo.com", "yimg.com", "yahooapis.com", "yahoo.net"],
        split_only: false,
    },
    Service {
        id: "snapchat",
        zh_name: None,
        name: "Snapchat",
        monogram: "S",
        hex: 0xE6B800,
        sites: &[
            "snapchat.com",
            "snap.com",
            "sc-cdn.net",
            "snapkit.com",
            "sc-static.net",
        ],
        split_only: false,
    },
    Service {
        id: "shoplive",
        zh_name: None,
        name: "Shoplive",
        monogram: "SL",
        hex: 0x000000,
        sites: &["shoplive.cloud"],
        split_only: false,
    },
    Service {
        id: "cloudflare",
        zh_name: None,
        name: "Cloudflare",
        monogram: "CF",
        hex: 0xF38020,
        sites: &[
            "cloudflare.com",
            "cloudflare-dns.com",
            "cloudflareinsights.com",
            "cloudflareclient.com",
            "cloudflarestream.com",
        ],
        split_only: false,
    },
    Service {
        id: "datadog",
        zh_name: None,
        name: "Datadog",
        monogram: "DD",
        hex: 0x632CA6,
        sites: &[
            "datadoghq.com",
            "datadoghq.eu",
            "datadog.com",
            "browser-intake-datadoghq.com",
            "browser-intake-datadoghq.eu",
            "ddog-gov.com",
        ],
        split_only: false,
    },
    Service {
        id: "dropbox",
        zh_name: None,
        name: "Dropbox",
        monogram: "DB",
        hex: 0x0061FF,
        sites: &[
            "dropbox.com",
            "dropboxapi.com",
            "dropboxstatic.com",
            "dropboxusercontent.com",
        ],
        split_only: false,
    },
    Service {
        id: "zoom",
        zh_name: None,
        name: "Zoom",
        monogram: "Z",
        hex: 0x2D8CFF,
        sites: &["zoom.us", "zoom.com"],
        split_only: false,
    },
    Service {
        id: "slack",
        zh_name: None,
        name: "Slack",
        monogram: "S",
        hex: 0x611F69,
        sites: &["slack.com", "slack-edge.com", "slack-imgs.com"],
        split_only: false,
    },
    Service {
        id: "discord",
        zh_name: None,
        name: "Discord",
        monogram: "D",
        hex: 0x5865F2,
        sites: &[
            "discord.com",
            "discord.gg",
            "discordapp.com",
            "discordapp.net",
            "discord.media",
        ],
        split_only: false,
    },
    Service {
        id: "reddit",
        zh_name: None,
        name: "Reddit",
        monogram: "R",
        hex: 0xFF4500,
        sites: &[
            "reddit.com",
            "redd.it",
            "redditmedia.com",
            "redditstatic.com",
        ],
        split_only: false,
    },
    Service {
        id: "steam",
        zh_name: None,
        name: "Steam",
        monogram: "St",
        hex: 0x1B2838,
        sites: &[
            "steampowered.com",
            "steamcommunity.com",
            "steamstatic.com",
            "steamcontent.com",
            "steamserver.net",
        ],
        split_only: false,
    },
    Service {
        id: "notion",
        zh_name: None,
        name: "Notion",
        monogram: "N",
        hex: 0x000000,
        sites: &["notion.so", "notion.com", "notion-static.com"],
        split_only: false,
    },
    Service {
        id: "line",
        zh_name: None,
        name: "LINE",
        monogram: "L",
        hex: 0x06C755,
        sites: &["line.me", "line-scdn.net", "line-apps.com", "naver.jp"],
        split_only: false,
    },
    Service {
        id: "tiktok",
        zh_name: None,
        name: "TikTok",
        monogram: "TT",
        hex: 0xFE2C55,
        sites: &[
            "tiktok.com",
            "tiktokcdn.com",
            "tiktokv.com",
            "tiktokcdn-us.com",
            "ibyteimg.com",
            "byteoversea.com",
        ],
        split_only: false,
    },
    Service {
        id: "tencent",
        zh_name: Some("微信 / 腾讯"),
        name: "WeChat / Tencent",
        monogram: "微",
        hex: 0x07C160,
        sites: &[
            "qq.com",
            "wechat.com",
            "weixin.com",
            "gtimg.cn",
            "gtimg.com",
            "qpic.cn",
            "qlogo.cn",
            "tencent.com",
            "myqcloud.com",
            "tencent-cloud.net",
            "qcloud.com",
            "wechatpay.com",
            "idqqimg.com",
        ],
        split_only: false,
    },
    Service {
        id: "douyin",
        zh_name: Some("抖音"),
        name: "Douyin",
        monogram: "抖",
        hex: 0x161823,
        sites: &[
            "douyin.com",
            "douyinpic.com",
            "douyinvod.com",
            "douyincdn.com",
            "douyinstatic.com",
            "amemv.com",
            "snssdk.com",
            "bytedance.com",
            "byteimg.com",
            "pstatp.com",
            "zjcdn.com",
            "bytecdn.cn",
            "ixigua.com",
        ],
        split_only: false,
    },
    Service {
        id: "toutiao",
        zh_name: Some("今日头条"),
        name: "Toutiao",
        monogram: "头",
        hex: 0xF04142,
        sites: &["toutiao.com", "toutiaoimg.com"],
        split_only: false,
    },
    Service {
        id: "kuaishou",
        zh_name: Some("快手"),
        name: "Kuaishou",
        monogram: "快",
        hex: 0xFF4906,
        sites: &[
            "kuaishou.com",
            "gifshow.com",
            "kwimgs.com",
            "yximgs.com",
            "kwaicdn.com",
        ],
        split_only: false,
    },
    Service {
        id: "bilibili",
        zh_name: Some("哔哩哔哩"),
        name: "Bilibili",
        monogram: "B",
        hex: 0x00A1D6,
        sites: &[
            "bilibili.com",
            "hdslb.com",
            "bilivideo.com",
            "bilivideo.cn",
            "biliapi.net",
            "biliapi.com",
            "biligame.com",
            "b23.tv",
        ],
        split_only: false,
    },
    Service {
        id: "xiaohongshu",
        zh_name: Some("小红书"),
        name: "Xiaohongshu",
        monogram: "红",
        hex: 0xFF2442,
        sites: &["xiaohongshu.com", "xhscdn.com", "xhslink.com"],
        split_only: false,
    },
    Service {
        id: "weibo",
        zh_name: Some("微博"),
        name: "Weibo",
        monogram: "博",
        hex: 0xE6162D,
        sites: &[
            "weibo.com",
            "weibo.cn",
            "sinaimg.cn",
            "sina.com.cn",
            "sina.cn",
        ],
        split_only: false,
    },
    Service {
        id: "alibaba",
        zh_name: Some("淘宝 / 阿里"),
        name: "Taobao / Alibaba",
        monogram: "淘",
        hex: 0xFF5000,
        sites: &[
            "taobao.com",
            "tmall.com",
            "alicdn.com",
            "alibaba.com",
            "mmstat.com",
            "tbcdn.cn",
            "ele.me",
        ],
        split_only: false,
    },
    Service {
        id: "alipay",
        zh_name: Some("支付宝"),
        name: "Alipay",
        monogram: "支",
        hex: 0x1677FF,
        sites: &["alipay.com", "alipayobjects.com", "alipay.cn"],
        split_only: false,
    },
    Service {
        id: "aliyun",
        zh_name: Some("阿里云"),
        name: "Alibaba Cloud",
        monogram: "云",
        hex: 0xFF6A00,
        sites: &["aliyun.com", "aliyuncs.com", "alibabacloud.com"],
        split_only: false,
    },
    Service {
        id: "xianyu",
        zh_name: Some("闲鱼"),
        name: "Xianyu",
        monogram: "闲",
        hex: 0xE6A800,
        sites: &["goofish.com", "xianyu.com"],
        split_only: false,
    },
    Service {
        id: "amap",
        zh_name: Some("高德地图"),
        name: "Amap",
        monogram: "高",
        hex: 0x0091FF,
        sites: &["amap.com", "autonavi.com"],
        split_only: false,
    },
    Service {
        id: "dingtalk",
        zh_name: Some("钉钉"),
        name: "DingTalk",
        monogram: "钉",
        hex: 0x0089FF,
        sites: &["dingtalk.com"],
        split_only: false,
    },
    Service {
        id: "youku",
        zh_name: Some("优酷"),
        name: "Youku",
        monogram: "优",
        hex: 0x00A1FF,
        sites: &["youku.com", "ykimg.com"],
        split_only: false,
    },
    Service {
        id: "jd",
        zh_name: Some("京东"),
        name: "JD.com",
        monogram: "京",
        hex: 0xE1251B,
        sites: &["jd.com", "360buyimg.com", "jdcloud.com", "jd.hk"],
        split_only: false,
    },
    Service {
        id: "pinduoduo",
        zh_name: Some("拼多多"),
        name: "Pinduoduo",
        monogram: "拼",
        hex: 0xE02E24,
        sites: &["pinduoduo.com", "yangkeduo.com", "pddpic.com", "pddugc.com"],
        split_only: false,
    },
    Service {
        id: "meituan",
        zh_name: Some("美团"),
        name: "Meituan",
        monogram: "美",
        hex: 0xFFC300,
        sites: &["meituan.com", "meituan.net", "dianping.com", "dpfile.com"],
        split_only: false,
    },
    Service {
        id: "baidu",
        zh_name: Some("百度"),
        name: "Baidu",
        monogram: "百",
        hex: 0x2932E1,
        sites: &[
            "baidu.com",
            "bdstatic.com",
            "bdimg.com",
            "bcebos.com",
            "baidupcs.com",
            "bdydns.com",
        ],
        split_only: false,
    },
    Service {
        id: "netease",
        zh_name: Some("网易"),
        name: "NetEase",
        monogram: "网",
        hex: 0xD43C33,
        sites: &[
            "163.com",
            "126.net",
            "126.com",
            "netease.com",
            "127.net",
            "163yun.com",
            "netease.im",
        ],
        split_only: false,
    },
    Service {
        id: "zhihu",
        zh_name: Some("知乎"),
        name: "Zhihu",
        monogram: "知",
        hex: 0x0066FF,
        sites: &["zhihu.com", "zhimg.com"],
        split_only: false,
    },
    Service {
        id: "feishu",
        zh_name: Some("飞书"),
        name: "Lark",
        monogram: "飞",
        hex: 0x3370FF,
        sites: &[
            "feishu.cn",
            "larksuite.com",
            "feishucdn.com",
            "larkoffice.com",
        ],
        split_only: false,
    },
    Service {
        id: "iqiyi",
        zh_name: Some("爱奇艺"),
        name: "iQIYI",
        monogram: "奇",
        hex: 0x00BE06,
        sites: &["iqiyi.com", "qiyipic.com", "iq.com", "71.am"],
        split_only: false,
    },
    Service {
        id: "xiaomi",
        zh_name: Some("小米"),
        name: "Xiaomi",
        monogram: "米",
        hex: 0xFF6900,
        sites: &[
            "xiaomi.com",
            "mi.com",
            "miui.com",
            "xiaomi.net",
            "mi-img.com",
        ],
        split_only: false,
    },
    Service {
        id: "huawei",
        zh_name: Some("华为"),
        name: "Huawei",
        monogram: "华",
        hex: 0xC7000B,
        sites: &[
            "huawei.com",
            "hicloud.com",
            "vmall.com",
            "dbankcdn.com",
            "huaweicloud.com",
        ],
        split_only: false,
    },
    Service {
        id: "trip",
        zh_name: Some("携程"),
        name: "Trip.com",
        monogram: "携",
        hex: 0x287DFA,
        sites: &["ctrip.com", "trip.com", "tripcdn.com", "c-ctrip.com"],
        split_only: false,
    },
    Service {
        id: "douban",
        zh_name: Some("豆瓣"),
        name: "Douban",
        monogram: "豆",
        hex: 0x00B51D,
        sites: &["douban.com", "doubanio.com"],
        split_only: false,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups() {
        let id = |site| match_site(site).map(|s| s.id);
        assert_eq!(id("googlevideo.com"), Some("youtube"));
        assert_eq!(
            id("swcdn.apple.com"),
            None,
            "split-only entries never show on the map"
        );
        assert_eq!(id("ts.net"), Some("tailscale"));
        assert_eq!(id("mozilla.net"), Some("mozilla"));
        assert_eq!(id("firefox.com"), Some("firefox"));
        assert_eq!(id("thunderbird.net"), Some("thunderbird"));
        assert_eq!(id("operacdn.com"), Some("opera"));
        assert_eq!(id("snapcraftcontent.com"), Some("ubuntu"));
        assert_eq!(id("unpkg.com"), Some("unpkg"));
        assert_eq!(id("yimg.com"), Some("yahoo"));
        assert_eq!(id("sc-cdn.net"), Some("snapchat"));
        assert_eq!(id("shoplive.cloud"), Some("shoplive"));
        assert_eq!(id("example.org"), None);
    }

    #[test]
    fn brand_top_level_domains() {
        let id = |site| match_site(site).map(|s| s.id);
        assert_eq!(id("static.microsoft"), Some("microsoft"));
        assert_eq!(id("blog.google"), Some("google"));
        assert_eq!(id("nic.apple"), Some("apple"));
        assert_eq!(id("nic.youtube"), Some("youtube"));
    }

    #[test]
    fn split_only_entries_are_never_matched() {
        assert!(SERVICES.iter().any(|s| s.split_only));
        for service in SERVICES.iter().filter(|s| s.split_only) {
            for site in service.sites {
                assert!(match_site(site).is_none_or(|m| !m.split_only), "{site}");
            }
        }
        for service in SERVICES {
            for site in service.sites {
                let found = match_site(site).expect(site);
                assert!(!found.split_only);
                assert_eq!(found.id, service.id, "{site}");
            }
        }
    }

    #[test]
    fn every_site_is_a_valid_name() {
        for service in SERVICES {
            for name in service.sites {
                assert!(
                    name.contains('.')
                        && !name.starts_with('.')
                        && name.chars().all(|c| c.is_ascii_lowercase()
                            || c.is_ascii_digit()
                            || c == '-'
                            || c == '.'),
                    "{}: {name}",
                    service.id
                );
            }
        }
    }

    #[test]
    fn no_site_belongs_to_two_services() {
        let mut seen = std::collections::HashMap::new();
        for service in SERVICES {
            for name in service.sites {
                assert_eq!(
                    seen.insert(*name, service.id),
                    None,
                    "{name} in two services"
                );
            }
        }
    }

    #[test]
    fn ids_are_unique_and_names_localise() {
        let mut ids = std::collections::HashSet::new();
        assert!(SERVICES.iter().all(|s| ids.insert(s.id)));
        let microsoft = SERVICES.iter().find(|s| s.id == "microsoft").unwrap();
        assert_eq!(microsoft.display_name(true), "微软");
        assert_eq!(microsoft.display_name(false), "Microsoft");
        let github = SERVICES.iter().find(|s| s.id == "github").unwrap();
        assert_eq!(github.display_name(true), "GitHub");
    }
}
