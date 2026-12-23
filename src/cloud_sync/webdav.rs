use std::{io::{Read, Write}, process::{Command, Stdio}};

const LIMIT: usize = 4 * 1024 * 1024;

pub(crate) struct Remote {
    pub bytes: Vec<u8>,
    pub etag: String,
}

pub(crate) struct WebDav {
    url: String,
    netrc: Option<std::path::PathBuf>,
}

impl WebDav {
    pub fn new(url: &str, netrc: Option<std::path::PathBuf>) -> Result<Self, String> {
        let (scheme, rest) = url.split_once("://").ok_or("HTTPS のファイル URL が必要です")?;
        let (host, path) = rest.split_once('/').ok_or("ファイル名が必要です")?;
        if !matches!(scheme, "http" | "https") || host.is_empty() || path.is_empty() || path.ends_with('/')
            || !host.bytes().all(|c| c.is_ascii_alphanumeric() || b".-:".contains(&c))
            || url.bytes().any(|c| !c.is_ascii_graphic() || b"?#@\\".contains(&c))
        { return Err("認証情報・クエリを含まない HTTPS ファイル URL を指定してください".into()); }
        if scheme == "http" && !(host == "127.0.0.1" || host.strip_prefix("127.0.0.1:").is_some_and(|p| p.parse::<u16>().is_ok())) {
            return Err("HTTP は 127.0.0.1 だけ利用できます".into());
        }
        Ok(Self { url: url.to_owned(), netrc })
    }

    pub fn pull(&self) -> Result<Option<Remote>, String> {
        let (code, bytes, tag) = self.request(None)?;
        match code {
            404 => Ok(None),
            200 if strong(&tag) => Ok(Some(Remote { bytes, etag: tag })),
            200 => Err("強い ETag がありません。同期を停止しました".into()),
            _ => Err(format!("取得失敗: HTTP {code}")),
        }
    }

    pub fn push(&self, bytes: &[u8], etag: Option<&str>) -> Result<(), String> {
        let (code, _, _) = self.request(Some((bytes, etag)))?;
        match code {
            200 | 201 | 204 => Ok(()),
            409 | 412 | 423 => Err("クラウドで競合またはロックが発生しました。再取得してください".into()),
            _ => Err(format!("送信失敗: HTTP {code}")),
        }
    }

    fn request(&self, upload: Option<(&[u8], Option<&str>)>) -> Result<(u16, Vec<u8>, String), String> {
        // Disable curlrc, redirects and URL globbing. Never expose netrc contents,
        // dialogue or server error pages via argv, stderr or diagnostics.
        let mut cmd = Command::new("curl");
        cmd.args(["--disable", "--silent", "--globoff", "--proto", "=http,https", "--connect-timeout", "8",
            "--max-time", "40", "--max-filesize", &LIMIT.to_string(), "--write-out", "\n%{http_code}\n%header{etag}", "--url", &self.url])
            .env_remove("SSLKEYLOGFILE").stderr(Stdio::null()).stdout(Stdio::piped()).stdin(Stdio::null());
        if self.url.starts_with("http://") { cmd.args(["--noproxy", "*"]); }
        if let Some(path) = &self.netrc { cmd.arg("--netrc-file").arg(path); }
        if let Some((bytes, expected)) = upload {
            if bytes.len() > LIMIT { return Err("台本が 4 MiB を超えています".into()); }
            let condition = match expected {
                Some(tag) if strong(tag) => format!("If-Match: {tag}"),
                Some(_) => return Err("ETag が不正です".into()),
                None => "If-None-Match: *".into(),
            };
            cmd.args(["--request", "PUT", "--header", "Content-Type: application/json", "--header", &condition,
                "--header", "Expect:", "--data-binary", "@-"]).stdin(Stdio::piped());
        }
        let mut child = cmd.spawn().map_err(|_| "curl を起動できません")?;
        let mut out = Vec::new();
        let read = (|| -> std::io::Result<()> {
            if let Some((bytes, _)) = upload { child.stdin.take().unwrap().write_all(bytes)?; }
            child.stdout.take().unwrap().take((LIMIT + 1024) as u64).read_to_end(&mut out)?;
            Ok(())
        })();
        if read.is_err() || out.len() >= LIMIT + 1024 { let _ = child.kill(); }
        let status = child.wait().map_err(|_| "curl の終了確認に失敗しました")?;
        if !status.success() || read.is_err() { return Err(format!("通信失敗 ({status})。接続と容量を確認し、再取得してください")); }
        let invalid = "curl の応答が不正です";
        let mut parts = out.rsplitn(3, |b| *b == b'\n');
        let tag = std::str::from_utf8(parts.next().ok_or(invalid)?).map_err(|_| invalid)?.to_owned();
        let code = std::str::from_utf8(parts.next().ok_or(invalid)?).map_err(|_| invalid)?.parse().map_err(|_| invalid)?;
        let len = parts.next().ok_or(invalid)?.len();
        if len > LIMIT { return Err("台本が 4 MiB を超えています".into()); }
        out.truncate(len);
        Ok((code, out, tag))
    }
}

fn strong(tag: &str) -> bool {
    tag.len() <= 512 && tag.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        .is_some_and(|s| s.bytes().all(|c| c.is_ascii_graphic() && c != b'"'))
}

#[cfg(test)]
#[path = "loopback.rs"]
mod tests;
