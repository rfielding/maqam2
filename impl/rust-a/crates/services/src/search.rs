//! `find_nam_captures(q)` (`nam.md` 3.3, 3.4; `services.md` 3.10): TONE3000 first, then a web
//! search whose HTML is mined for capture pages and direct `.nam` links. Used by `nam search`
//! and by the LLM tool of the same name. No input, however malformed, panics.

use std::time::Duration;

use crate::net::{fetch, HttpFailure, HttpRequest, Net, BODY_LIMIT};
use crate::util::{cut_chars, entity_decode, percent_decode, query_encode, scheme_host, strip_tags};

/// `terms(q)` (`nam.md` 3.3).
pub fn terms(q: &str) -> String {
    let l = q.to_ascii_lowercase();
    let flavor = ["distorted", "distortion", "overdrive", "fuzz", "crunch", "high gain", "clean"].into_iter().find(|f| l.contains(f));
    let instrument = ["bass", "guitar"].into_iter().find(|i| l.contains(i));
    match (flavor, instrument) {
        (Some(f), Some(i)) => format!("{} {}", f, i),
        (Some(f), None) => f.to_string(),
        (None, Some(i)) => i.to_string(),
        (None, None) => q.trim().to_string(),
    }
}

/// The cache-name form of a TONE3000 title (`nam.md` 3.4 step 1).
pub fn tone_name(title: &str, id: u64) -> String {
    let mut s = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
        } else if !s.ends_with('_') {
            s.push('_');
        }
    }
    let s = s.trim_matches('_');
    let s = cut_chars(s, 40);
    if s.is_empty() {
        format!("tone_{}", id)
    } else {
        s
    }
}

/// One TONE3000 search result: (id, title, name).
pub type ToneResult = (u64, String, String);

/// Parse a TONE3000 search answer (`nam.md` 3.4 step 1).
pub fn parse_tone_search(body: &str) -> Result<Vec<ToneResult>, String> {
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    if let Some(data) = v.get("data").and_then(|d| d.as_array()) {
        for el in data {
            let Some(id) = el.get("id").and_then(|i| i.as_u64()) else { continue };
            let title = el.get("title").and_then(|t| t.as_str()).unwrap_or("TONE3000 tone").trim().to_string();
            let name = tone_name(&title, id);
            out.push((id, title, name));
        }
    }
    Ok(out)
}

/// The TONE3000 answer text.
pub fn tone_answer(q: &str, results: &[ToneResult]) -> String {
    let mut s = format!("TONE3000 NAM A2 results for `{}` (portable commands ready to apply):", q);
    for (id, title, name) in results {
        s.push_str(&format!("\n- {} — `nam tone3000 {} as {}`", title, id, name));
    }
    s
}

/// Every `href="…"` of a page: (raw href, the text after its closing quote).
fn hrefs(html: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = html[pos..].find("href=\"") {
        let start = pos + i + 6;
        let Some(j) = html[start..].find('"') else { break };
        out.push((html[start..start + j].to_string(), start + j + 1));
        pos = start + j + 1;
    }
    out
}

/// One search result: (title, url).
pub type Link = (String, String);

/// Step 3: results from the search page, at most 8.
pub fn extract_results(html: &str) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    for (raw, after) in hrefs(html) {
        if out.len() >= 8 {
            break;
        }
        let href = entity_decode(&raw);
        let redirect = ["//duckduckgo.com/l/?", "https://duckduckgo.com/l/?", "http://duckduckgo.com/l/?", "/l/?"]
            .into_iter()
            .find(|p| href.starts_with(p));
        let url = match redirect {
            Some(p) => match href[p.len()..].split('&').find(|part| part.starts_with("uddg=")) {
                Some(part) => percent_decode(&part[5..]),
                None => href.clone(),
            },
            None => href.clone(),
        };
        if !(url.starts_with("https://") || url.starts_with("http://")) || out.iter().any(|(_, u)| *u == url) {
            continue;
        }
        let mut title = String::new();
        if let Some(gt) = html[after..].find('>') {
            let tstart = after + gt + 1;
            if let Some(end) = html[tstart..].find("</a>") {
                title = strip_tags(&html[tstart..tstart + end]);
            }
        }
        if title.is_empty() {
            title = url.clone();
        }
        let hay = format!("{} {}", url, title).to_lowercase();
        if ["neural amp modeler", ".nam", "tonehunt", "nam capture"].iter().any(|k| hay.contains(k)) {
            out.push((title, url));
        }
    }
    out
}

/// Step 4: up to 4 `.nam` links of a result page.
pub fn page_links(html: &str, page_url: &str) -> Vec<Link> {
    let mut out: Vec<Link> = Vec::new();
    let base = scheme_host(page_url);
    for (raw, _) in hrefs(html) {
        if out.len() >= 4 {
            break;
        }
        let href = entity_decode(&raw);
        let url = if href.starts_with("https://") || href.starts_with("http://") {
            href
        } else if let Some(rest) = href.strip_prefix("//") {
            format!("https://{}", rest)
        } else if href.starts_with('/') {
            match base {
                Some((s, h)) => format!("{}://{}{}", s, h, href),
                None => continue,
            }
        } else {
            continue;
        };
        if !url.to_lowercase().contains(".nam") || out.iter().any(|(_, u)| *u == url) {
            continue;
        }
        let last = url.rsplit('/').next().unwrap_or("");
        let title = percent_decode(last);
        let title = if title.is_empty() { "NAM download".to_string() } else { title };
        out.push((title, url));
    }
    out
}

/// Step 5: the answer text from the direct links and the results.
pub fn web_answer(q: &str, direct: &[Link], results: &[Link]) -> String {
    let mut list: Vec<&Link> = Vec::new();
    for l in direct.iter().chain(results.iter()) {
        if !list.iter().any(|x| x.1 == l.1) {
            list.push(l);
        }
    }
    if list.is_empty() {
        return format!(
            "No NAM capture links were found for `{}`. Try a more specific query such as `Mesa Mark IIC+ NAM`, `5150 NAM`, or paste a direct .nam URL and run `nam import URL as name`.",
            q
        );
    }
    let mut s = format!(
        "Real search results for `{}`:\nUse a direct .nam URL with `nam import URL as name`; if a result is a page, open it and copy the .nam download URL.",
        q
    );
    for (k, (title, url)) in list.iter().enumerate() {
        s.push_str(&format!("\n{}. {} — {}", k + 1, title, url));
    }
    s
}

/// `find_nam_captures(q)`. `token` supplies a usable TONE3000 token (4.3), or `None`.
pub fn find_nam_captures(net: &dyn Net, q: &str, token: &mut dyn FnMut() -> Option<String>) -> Result<String, String> {
    if let Some(tok) = token() {
        let url = format!(
            "https://www.tone3000.com/api/v1/tones/search?query={}&page=1&page_size=5&sort=best-match&format=nam&architecture=2",
            query_encode(&terms(q))
        );
        let req = HttpRequest::get(&url, Duration::from_secs(20))
            .header("Authorization", &format!("Bearer {}", tok))
            .header("Content-Type", "application/json");
        if let Ok(body) = fetch(net, req, BODY_LIMIT) {
            if let Ok(results) = parse_tone_search(&String::from_utf8_lossy(&body)) {
                if !results.is_empty() {
                    return Ok(tone_answer(q, &results));
                }
            }
        }
    }
    let url = format!(
        "https://duckduckgo.com/html/?q={}",
        query_encode(&format!("{} Neural Amp Modeler NAM capture download", q))
    );
    let html = match fetch(net, HttpRequest::get(&url, Duration::from_secs(20)), BODY_LIMIT) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(HttpFailure::Status { code, body }) => {
            return Err(format!(
                "NAM search HTTP {} for `{}`: {}; try a different query, or paste a direct .nam URL and run `nam import URL as name`",
                code,
                q,
                crate::net::http_detail(&body, false)
            ))
        }
        Err(HttpFailure::Transport(reason)) => {
            return Err(format!(
                "NAM search failed for `{}`: {}; check your network connection, or paste a direct .nam URL and run `nam import URL as name`",
                q, reason
            ))
        }
        Err(HttpFailure::TooLarge) => {
            return Err(
                "NAM search response could not be read: response larger than 4 MiB; paste a direct .nam URL and run `nam import URL as name`"
                    .to_string(),
            )
        }
    };
    let results = extract_results(&html);
    let mut direct: Vec<Link> = results.iter().filter(|(_, u)| u.to_lowercase().contains(".nam")).cloned().collect();
    for (_, page) in results.iter().filter(|(_, u)| !u.to_lowercase().contains(".nam")).take(4) {
        if direct.len() >= 8 {
            break;
        }
        if let Ok(b) = fetch(net, HttpRequest::get(page, Duration::from_secs(10)), BODY_LIMIT) {
            for l in page_links(&String::from_utf8_lossy(&b), page) {
                if !direct.iter().any(|d| d.1 == l.1) {
                    direct.push(l);
                }
            }
        }
    }
    Ok(web_answer(q, &direct, &results))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_t22_tone3000_terms_and_names() {
        assert_eq!(terms("Metallica Mesa"), "Metallica Mesa");
        assert_eq!(terms("distorted bass tone"), "distorted bass");
        assert_eq!(terms("clean guitar"), "clean guitar");
        assert_eq!(terms("Crunch"), "crunch");
        let r = parse_tone_search(r#"{"data":[{"id":42,"title":"  Mesa Boogie -- Mark IIC+ (Lead)! "},{"id":7,"title":"!!!"},{"id":"x"}]}"#).unwrap();
        assert_eq!(
            r,
            vec![
                (42, "Mesa Boogie -- Mark IIC+ (Lead)!".to_string(), "mesa_boogie_mark_iic_lead".to_string()),
                (7, "!!!".to_string(), "tone_7".to_string())
            ]
        );
    }

    #[test]
    fn nam_c24_tone3000_parsing() {
        assert_eq!(terms("heavy distorted guitar tone"), "distorted guitar");
        assert_eq!(terms("Mesa clean"), "clean");
        assert_eq!(terms("JCM800"), "JCM800");
        let r = parse_tone_search(
            r#"{"data":[{"id":41179,"title":"  Marshall JCM800 2203x (Lead!) "},{"id":"7"},{"id":9,"title":"!!!"},{"id":10}]}"#,
        )
        .unwrap();
        assert_eq!(
            r,
            vec![
                (41179, "Marshall JCM800 2203x (Lead!)".to_string(), "marshall_jcm800_2203x_lead".to_string()),
                (9, "!!!".to_string(), "tone_9".to_string()),
                (10, "TONE3000 tone".to_string(), "tone3000_tone".to_string()),
            ]
        );
        assert_eq!(
            tone_answer("q", &r[..1]),
            "TONE3000 NAM A2 results for `q` (portable commands ready to apply):\n- Marshall JCM800 2203x (Lead!) — `nam tone3000 41179 as marshall_jcm800_2203x_lead`"
        );
    }

    #[test]
    fn nam_c25_html_extraction() {
        let html = r#"<a href="//duckduckgo.com/l/?kh=-1&amp;uddg=https%3A%2F%2Ftonehunt.org%2Fm%2F1">Tone<b>Hunt</b> &amp; NAM</a><a href="https://example.com/x">Cooking</a><a href="https://a.test/amp.nam">Amp</a>"#;
        assert_eq!(
            extract_results(html),
            vec![
                ("ToneHunt & NAM".to_string(), "https://tonehunt.org/m/1".to_string()),
                ("Amp".to_string(), "https://a.test/amp.nam".to_string())
            ]
        );
        let page = r#"<a href="/files/My%20Amp.nam">x</a> <a href="//cdn.test/b.NAM">y</a> <a href="rel.nam">z</a>"#;
        assert_eq!(
            page_links(page, "https://p.test/dir/page"),
            vec![
                ("My Amp.nam".to_string(), "https://p.test/files/My%20Amp.nam".to_string()),
                ("b.NAM".to_string(), "https://cdn.test/b.NAM".to_string())
            ]
        );
        assert_eq!(percent_decode("%E2%82%AC+%zz%é"), "€ %zz%é");
    }

    #[test]
    fn malformed_html_never_panics() {
        for s in ["href=\"", "href=\"x", "<a href=\"https://a.nam\">", "href=\"https://a.nam\">é</a", "\u{1F600}href=\"/l/?uddg=%\"></a>"] {
            let _ = extract_results(s);
            let _ = page_links(s, "https://p.test/x");
            let _ = page_links(s, "garbage");
        }
        assert!(parse_tone_search("{").is_err());
        assert!(parse_tone_search("[]").unwrap().is_empty());
    }

    #[test]
    fn answers() {
        assert!(web_answer("q", &[], &[]).starts_with("No NAM capture links were found for `q`."));
        let a = web_answer("q", &[("A".into(), "https://a/x.nam".into())], &[("A".into(), "https://a/x.nam".into()), ("B".into(), "https://b/".into())]);
        assert_eq!(a, "Real search results for `q`:\nUse a direct .nam URL with `nam import URL as name`; if a result is a page, open it and copy the .nam download URL.\n1. A — https://a/x.nam\n2. B — https://b/");
    }
}
