//! Collection-scoped DAV transport. Never follow redirects or server-supplied URLs.
use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};

use super::Result;

const DAV: &str = "DAV:";
const CAL: &str = "urn:ietf:params:xml:ns:caldav";
const INVALID: &str = "incomplete or invalid DAV response";
const NETWORK: &str = "connection failed or response too large, retry sync";
const PROPS: &str = "<d:prop><d:getetag/><c:calendar-data/></d:prop>";

pub(super) struct Client<'a> {
    url: &'a str,
    path: &'a str,
    netrc: &'a str,
}

pub(super) struct Resource {
    pub etag: String,
    pub data: String,
}

#[derive(Default)]
pub(super) struct Changes {
    pub token: Option<String>,
    pub entries: BTreeMap<String, Option<Resource>>,
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn safe_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    !path
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '?' | '#' | '\\'))
        && !path.split('/').any(|p| matches!(p, "." | ".."))
        && !["%2e", "%2f", "%5c"].iter().any(|s| lower.contains(s))
}

fn status(node: roxmltree::Node<'_, '_>) -> Option<u16> {
    node.children()
        .find(|n| n.has_tag_name((DAV, "status")))?
        .text()?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

impl<'a> Client<'a> {
    pub(super) fn new(url: &'a str, netrc: &'a str) -> Result<Self> {
        let (scheme, rest) = url.split_once("://").ok_or("expected collection URL")?;
        let (host, _) = rest.split_once('/').ok_or("expected collection path")?;
        let path = rest.strip_prefix(host).ok_or(INVALID)?;
        if !(scheme == "https" || (scheme == "http" && host.split(':').next() == Some("127.0.0.1")))
            || host.is_empty()
            || host.contains('@')
            || !safe_path(url)
            || !path.ends_with('/')
            || url.len() > 4096
        {
            return Err("use an HTTPS collection URL ending in / and a separate netrc file");
        }
        Ok(Self { url, path, netrc })
    }

    fn member(&self, href: &str) -> Result<String> {
        let name = href
            .strip_prefix(self.url)
            .or_else(|| href.strip_prefix(self.path))
            .unwrap_or(href);
        if name.is_empty() || name.len() > 1024 || name.contains('/') || !safe_path(name) {
            return Err("unexpected collection member");
        }
        Ok(name.to_owned())
    }

    fn request(
        &self,
        method: &str,
        name: &str,
        body: &str,
        condition: Option<&str>,
    ) -> Result<(u16, String)> {
        if !name.is_empty() && self.member(name)? != name {
            return Err(INVALID);
        }
        let mut cmd = Command::new("/usr/bin/curl");
        cmd.args([
            "-q",
            "--silent",
            "--globoff",
            "--noproxy",
            "127.0.0.1",
            "--netrc-file",
            self.netrc,
            "--connect-timeout",
            "10",
            "--max-time",
            "120",
            "--max-filesize",
            "67108864",
            "--write-out",
            "\n%{http_code}",
            "--request",
            method,
        ]);
        if method == "REPORT" {
            cmd.args([
                "-H",
                "Depth: 1",
                "-H",
                "Content-Type: application/xml; charset=utf-8",
                "--retry",
                "2",
                "--retry-max-time",
                "30",
            ]);
        } else if method == "PUT" {
            cmd.args(["-H", "Content-Type: text/calendar; charset=utf-8"]);
        }
        if let Some(tag) = condition {
            if tag == "*" {
                cmd.args(["-H", "If-None-Match: *"]);
            } else {
                if !strong_tag(tag) {
                    return Err("cannot write without a strong ETag");
                }
                cmd.arg("-H").arg(format!("If-Match: {tag}"));
            }
        }
        if !body.is_empty() {
            cmd.args(["--data-binary", "@-"]);
        }
        let mut child = cmd
            .arg("--url")
            .arg(format!("{}{name}", self.url))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|_| "curl unavailable")?;
        let sent = child
            .stdin
            .take()
            .ok_or(NETWORK)?
            .write_all(body.as_bytes());
        let output = child.wait_with_output().map_err(|_| NETWORK)?;
        if sent.is_err() || !output.status.success() {
            return Err(NETWORK);
        }
        let mut text = String::from_utf8(output.stdout).map_err(|_| INVALID)?;
        let (content, code) = text.rsplit_once('\n').ok_or(INVALID)?;
        let status = code.parse().map_err(|_| INVALID)?;
        text.truncate(content.len());
        Ok((status, text))
    }

    fn parse(&self, text: &str) -> Result<Changes> {
        let doc = roxmltree::Document::parse_with_options(
            text,
            roxmltree::ParsingOptions {
                nodes_limit: 1_500_000,
                ..Default::default()
            },
        )
        .map_err(|_| INVALID)?;
        let root = doc.root_element();
        if !root.has_tag_name((DAV, "multistatus")) {
            return Err(INVALID);
        }
        let mut result = Changes::default();
        for row in root.children().filter(roxmltree::Node::is_element) {
            if row.has_tag_name((DAV, "sync-token")) {
                let token = row.text().ok_or(INVALID)?;
                if token.len() > 4096 || token.is_empty() {
                    return Err(INVALID);
                }
                result.token = Some(token.to_owned());
                continue;
            }
            if !row.has_tag_name((DAV, "response")) {
                return Err(INVALID);
            }
            let href = row
                .children()
                .find(|n| n.has_tag_name((DAV, "href")))
                .and_then(|n| n.text())
                .ok_or(INVALID)?;
            let name = self.member(href)?;
            let value = match status(row) {
                Some(404) => None,
                Some(_) => return Err(INVALID),
                None => {
                    let mut tag = None;
                    let mut data = None;
                    for propstat in row
                        .children()
                        .filter(|n| n.has_tag_name((DAV, "propstat")) && status(*n) == Some(200))
                    {
                        for prop in propstat
                            .children()
                            .filter(|n| n.has_tag_name((DAV, "prop")))
                            .flat_map(|p| p.children())
                        {
                            if prop.has_tag_name((DAV, "getetag")) {
                                tag = prop.text();
                            }
                            if prop.has_tag_name((CAL, "calendar-data")) {
                                data = prop.text();
                            }
                        }
                    }
                    let etag = tag.ok_or(INVALID)?;
                    if etag.len() > 1024 || etag == "*" || etag.is_empty() {
                        return Err(INVALID);
                    }
                    Some(Resource {
                        etag: etag.to_owned(),
                        data: data.unwrap_or_default().to_owned(),
                    })
                }
            };
            if result.entries.insert(name, value).is_some()
                || result.entries.len() > crate::persistence::MAX_EVENTS
            {
                return Err(INVALID);
            }
        }
        Ok(result)
    }

    pub(super) fn changes(&self, token: Option<&str>) -> Result<(Changes, bool)> {
        // A collection can exceed the server's per-report event limit.
        // List ETags first, then fetch bounded groups of bodies.
        let props = if token.is_some() {
            PROPS
        } else {
            "<d:prop><d:getetag/></d:prop>"
        };
        let body = format!(
            r#"<d:sync-collection xmlns:d="DAV:" xmlns:c="{CAL}"><d:sync-token>{}</d:sync-token><d:sync-level>1</d:sync-level>{props}</d:sync-collection>"#,
            xml(token.unwrap_or_default())
        );
        match self.request("REPORT", "", &body, None)? {
            (207, text) => match self.parse(&text) {
                Ok(changes) if changes.token.is_some() => return Ok((changes, token.is_some())),
                Ok(_) => (),
                Err(error) => return Err(error),
            },
            (400 | 403 | 405 | 409 | 501, _) => (),
            _ => return Err("sync report failed"),
        }
        let query = format!(
            r#"<c:calendar-query xmlns:d="DAV:" xmlns:c="{CAL}"><d:prop><d:getetag/></d:prop><c:filter><c:comp-filter name="VCALENDAR"><c:comp-filter name="VEVENT"/></c:comp-filter></c:filter></c:calendar-query>"#
        );
        let (207, text) = self.request("REPORT", "", &query, None)? else {
            return Err("calendar query failed");
        };
        Ok((self.parse(&text)?, false))
    }

    pub(super) fn hydrate(&self, changes: &mut Changes) -> Result<()> {
        let missing: Vec<_> = changes
            .entries
            .iter()
            .filter_map(|(name, item)| {
                item.as_ref()
                    .filter(|r| r.data.is_empty())
                    .map(|_| name.clone())
            })
            .collect();
        let mut bytes = 0usize;
        for names in missing.chunks(512) {
            let mut rows = self.multiget(names)?;
            for name in names {
                let item = rows.entries.remove(name).ok_or(INVALID)?.ok_or(INVALID)?;
                bytes = bytes.saturating_add(item.data.len());
                if bytes > crate::persistence::MAX_STATE_FILE_BYTES
                    || item.data.is_empty()
                    || changes.entries[name]
                        .as_ref()
                        .is_none_or(|old| old.etag != item.etag)
                {
                    return Err("calendar changed during download or exceeds storage limits");
                }
                changes.entries.insert(name.clone(), Some(item));
            }
        }
        Ok(())
    }

    pub(super) fn get(&self, name: &str) -> Result<Option<Resource>> {
        self.multiget(&[name.to_owned()])?
            .entries
            .remove(name)
            .ok_or(INVALID)
    }

    fn multiget(&self, names: &[String]) -> Result<Changes> {
        let mut hrefs = String::new();
        for name in names {
            if self.member(name)? != *name {
                return Err(INVALID);
            }
            use std::fmt::Write as _;
            let _ = write!(hrefs, "<d:href>{}{}</d:href>", xml(self.path), xml(name));
        }
        let query = format!(
            r#"<c:calendar-multiget xmlns:d="DAV:" xmlns:c="{CAL}">{PROPS}{hrefs}</c:calendar-multiget>"#
        );
        let (207, text) = self.request("REPORT", "", &query, None)? else {
            return Err("calendar read failed");
        };
        self.parse(&text)
    }

    pub(super) fn write(&self, name: &str, tag: &str, body: Option<&str>) -> Result<()> {
        match self.request(
            if body.is_some() { "PUT" } else { "DELETE" },
            name,
            body.unwrap_or_default(),
            Some(tag),
        )? {
            (200 | 201 | 204, _) => Ok(()),
            (412, _) => Err("event changed on server, retry to reconcile"),
            _ => Err("server refused calendar change"),
        }
    }
}

fn strong_tag(tag: &str) -> bool {
    tag.len() >= 2
        && tag.starts_with('"')
        && tag.ends_with('"')
        && !tag.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_namespaces_encoded_members_and_tombstones() {
        let client = Client::new("https://example.org/a/", "").unwrap();
        let data = r#"<multistatus xmlns="DAV:" xmlns:x="urn:ietf:params:xml:ns:caldav">
        <response><href>https://example.org/a/one%20two.ics</href>
        <propstat><prop><getetag>W/&quot;v&quot;</getetag></prop><status>HTTP/1.1 200 OK</status></propstat>
        <propstat><prop><x:calendar-data><![CDATA[calendar]]></x:calendar-data></prop><status>HTTP/1.1 200 OK</status></propstat></response>
        <response><href>/a/gone.ics</href><status>HTTP/1.1 404 Not Found</status></response>
        <sync-token>a&amp;b</sync-token></multistatus>"#;
        let changes = client.parse(data).unwrap();
        assert_eq!(changes.token.as_deref(), Some("a&b"));
        assert!(!strong_tag(
            &changes.entries["one%20two.ics"].as_ref().unwrap().etag
        ));
        assert!(changes.entries["gone.ics"].is_none());
        assert!(client.parse(&data.replace("404", "503")).is_err());
        assert!(
            client
                .parse(&data.replace("/a/gone.ics", "/other/gone.ics"))
                .is_err()
        );
        assert!(
            client
                .parse(&data.replace("200 OK", "403 Forbidden"))
                .is_err()
        );
    }
}
