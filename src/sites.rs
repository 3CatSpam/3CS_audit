//! Well-known sites the address field completes to, most visited first: typing `inst`
//! offers `instagram.com`. Recent audits are offered before these.

pub const POPULAR: &[&str] = &[
    // Global
    "google.com",
    "youtube.com",
    "facebook.com",
    "instagram.com",
    "wikipedia.org",
    "x.com",
    "twitter.com",
    "reddit.com",
    "whatsapp.com",
    "amazon.com",
    "tiktok.com",
    "linkedin.com",
    "chatgpt.com",
    "openai.com",
    "claude.ai",
    "anthropic.com",
    "bing.com",
    "yahoo.com",
    "microsoft.com",
    "apple.com",
    "netflix.com",
    "live.com",
    "outlook.com",
    "office.com",
    "github.com",
    "gitlab.com",
    "stackoverflow.com",
    "twitch.tv",
    "pinterest.com",
    "discord.com",
    "telegram.org",
    "spotify.com",
    "duckduckgo.com",
    "ebay.com",
    "aliexpress.com",
    "temu.com",
    "shein.com",
    "paypal.com",
    "imdb.com",
    "quora.com",
    "medium.com",
    "substack.com",
    "tumblr.com",
    "snapchat.com",
    "threads.net",
    "bsky.app",
    "mastodon.social",
    "zoom.us",
    "dropbox.com",
    "notion.so",
    "figma.com",
    "canva.com",
    "adobe.com",
    "slack.com",
    "trello.com",
    "atlassian.com",
    "salesforce.com",
    "shopify.com",
    "wordpress.com",
    "wordpress.org",
    "wix.com",
    "squarespace.com",
    "cloudflare.com",
    "vercel.com",
    "netlify.com",
    "heroku.com",
    "aws.amazon.com",
    "azure.microsoft.com",
    "cloud.google.com",
    "developer.mozilla.org",
    "mozilla.org",
    "w3.org",
    "schema.org",
    "web.dev",
    "developers.google.com",
    "search.google.com",
    "pagespeed.web.dev",
    "npmjs.com",
    "crates.io",
    "docs.rs",
    "rust-lang.org",
    "python.org",
    "pypi.org",
    "huggingface.co",
    "kaggle.com",
    "arxiv.org",
    "archive.org",
    "maps.google.com",
    "mail.google.com",
    "drive.google.com",
    "docs.google.com",
    "news.google.com",
    "translate.google.com",
    "gemini.google.com",
    "icloud.com",
    "booking.com",
    "airbnb.com",
    "tripadvisor.com",
    "expedia.com",
    "uber.com",
    "walmart.com",
    "target.com",
    "bestbuy.com",
    "ikea.com",
    "etsy.com",
    "samsung.com",
    "nike.com",
    "zara.com",
    "hm.com",
    "steampowered.com",
    "epicgames.com",
    "roblox.com",
    "minecraft.net",
    "playstation.com",
    "xbox.com",
    "nintendo.com",
    "bbc.com",
    "bbc.co.uk",
    "cnn.com",
    "nytimes.com",
    "theguardian.com",
    "washingtonpost.com",
    "reuters.com",
    "bloomberg.com",
    "forbes.com",
    "wsj.com",
    "theverge.com",
    "techcrunch.com",
    "wired.com",
    "espn.com",
    "weather.com",
    "craigslist.org",
    "indeed.com",
    "glassdoor.com",
    "fiverr.com",
    "upwork.com",
    "coursera.org",
    "udemy.com",
    "khanacademy.org",
    "duolingo.com",
    "deepl.com",
    "wikimedia.org",
    "wiktionary.org",
    "fandom.com",
    "vimeo.com",
    "dailymotion.com",
    "soundcloud.com",
    "deezer.com",
    "disneyplus.com",
    "primevideo.com",
    "hulu.com",
    "max.com",
    "crunchyroll.com",
    // France
    "google.fr",
    "amazon.fr",
    "leboncoin.fr",
    "orange.fr",
    "free.fr",
    "sfr.fr",
    "bouyguestelecom.fr",
    "laposte.fr",
    "laposte.net",
    "lemonde.fr",
    "lefigaro.fr",
    "liberation.fr",
    "leparisien.fr",
    "ouest-france.fr",
    "20minutes.fr",
    "francetvinfo.fr",
    "france.tv",
    "radiofrance.fr",
    "franceinter.fr",
    "bfmtv.com",
    "tf1info.fr",
    "tf1.fr",
    "m6.fr",
    "canalplus.com",
    "arte.tv",
    "lequipe.fr",
    "marmiton.org",
    "allocine.fr",
    "doctolib.fr",
    "ameli.fr",
    "impots.gouv.fr",
    "service-public.fr",
    "caf.fr",
    "francetravail.fr",
    "gouv.fr",
    "legifrance.gouv.fr",
    "sncf-connect.com",
    "sncf.com",
    "ratp.fr",
    "blablacar.fr",
    "cdiscount.com",
    "fnac.com",
    "darty.com",
    "boulanger.com",
    "carrefour.fr",
    "e.leclerc",
    "auchan.fr",
    "intermarche.com",
    "lidl.fr",
    "decathlon.fr",
    "leroymerlin.fr",
    "castorama.fr",
    "vinted.fr",
    "backmarket.fr",
    "veepee.fr",
    "creditagricole.fr",
    "credit-agricole.fr",
    "labanquepostale.fr",
    "societegenerale.fr",
    "mabanque.bnpparibas",
    "boursorama.com",
    "boursobank.com",
    "lcl.fr",
    "pagesjaunes.fr",
    "seloger.com",
    "jeuxvideo.com",
    "numerama.com",
    "01net.com",
    "lesnumeriques.com",
    "clubic.com",
    "fr.wikipedia.org",
    "qwant.com",
    "ecosia.org",
];

/// Whether `typed` is worth looking up online: a name being typed (letters, digits,
/// hyphens), not an address with a dot, slash or scheme already in it.
pub fn should_look_up(typed: &str) -> bool {
    let start_of_address = |p: &str| p.len() >= typed.len() && p[..typed.len()].eq_ignore_ascii_case(typed);
    typed.chars().count() >= 2
        && typed.chars().all(|c| c.is_alphanumeric() || c == '-')
        && !start_of_address("https")
        && !start_of_address("www")
}

/// Sites whose name starts with `typed`, from Clearbit's public company autocomplete
/// (no key). Only what was typed is sent. Empty on any failure.
pub fn look_up(typed: &str) -> Vec<String> {
    let mut url = url::Url::parse("https://autocomplete.clearbit.com/v1/companies/suggest").expect("valid URL");
    url.query_pairs_mut().append_pair("query", typed);
    let Ok(mut resp) = crate::net::agent(std::time::Duration::from_secs(4)).get(url.as_str()).call() else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = resp.body_mut().read_to_string() else { return Vec::new() };
    serde_json::from_str(&body).map(|v| domains(&v)).unwrap_or_default()
}

fn domains(v: &serde_json::Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("domain")?.as_str())
        .map(|d| d.trim().to_ascii_lowercase())
        .filter(|d| d.contains('.') && !d.contains(char::is_whitespace))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_rules() {
        assert!(should_look_up("inst"));
        assert!(should_look_up("le-monde"));
        assert!(!should_look_up("i"));
        assert!(!should_look_up("inst.com"));
        assert!(!should_look_up("https"));
        assert!(!should_look_up("a b"));
    }

    #[test]
    fn reads_domains() {
        let v = serde_json::json!([
            {"name": "Instagram", "domain": "Instagram.com", "logo": null},
            {"name": "Bad", "domain": "nodot"},
            {"name": "None"}
        ]);
        assert_eq!(domains(&v), vec!["instagram.com".to_string()]);
    }
}
