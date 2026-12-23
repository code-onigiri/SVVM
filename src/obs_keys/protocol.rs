//! One OBS v5 request per connection, no event subscription or implicit retries.
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs::File, io::{self, Read, Write}, net::{Ipv4Addr, TcpStream}, time::{Duration, Instant}};

const LIMIT: usize = 1 << 20;
const TIMEOUT: Duration = Duration::from_secs(4);

fn accept(key: &str) -> String {
    let mut hash = sha1_smol::Sha1::from(key.as_bytes());
    hash.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    STANDARD.encode(hash.digest().bytes())
}

struct Socket {
    stream: TcpStream,
    random: File,
    deadline: Instant,
}

impl Socket {
    fn read(&mut self, data: &mut [u8]) -> io::Result<()> {
        let mut offset = 0;
        while offset < data.len() {
            let remaining = self.deadline.checked_duration_since(Instant::now()).ok_or(io::ErrorKind::TimedOut)?;
            self.stream.set_read_timeout(Some(remaining))?;
            let n = self.stream.read(&mut data[offset..])?;
            if n == 0 { return Err(io::ErrorKind::UnexpectedEof.into()); }
            offset += n;
        }
        Ok(())
    }

    fn connect(port: u16) -> io::Result<Self> {
        let stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        let mut ws = Self { stream, random: File::open("/dev/urandom")?, deadline: Instant::now() + TIMEOUT };
        let mut nonce = [0;16];
        ws.random.read_exact(&mut nonce)?;
        let key = STANDARD.encode(nonce);
        write!(ws.stream, "GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: obswebsocket.json\r\n\r\n")?;
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            if headers.len() >= 8192 { return Err(io::ErrorKind::InvalidData.into()); }
            let mut byte = [0];
            ws.read(&mut byte)?;
            headers.push(byte[0]);
        }
        let text = std::str::from_utf8(&headers).map_err(|_| io::ErrorKind::InvalidData)?;
        let header = |name: &str| text.lines().filter_map(|line| line.split_once(':'))
            .find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim()).unwrap_or_default();
        if text.split_ascii_whitespace().take(2).ne(["HTTP/1.1", "101"])
            || !header("Upgrade").eq_ignore_ascii_case("websocket")
            || !header("Connection").split(',').any(|v| v.trim().eq_ignore_ascii_case("upgrade"))
            || header("Sec-WebSocket-Accept") != accept(&key)
            || !matches!(header("Sec-WebSocket-Protocol"), "" | "obswebsocket.json") {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "OBS WebSocket upgrade failed"));
        }
        Ok(ws)
    }

    fn send(&mut self, opcode: u8, data: &mut [u8]) -> io::Result<()> {
        let mut mask = [0;4];
        self.random.read_exact(&mut mask)?;
        let mut frame = Vec::with_capacity(14 + data.len());
        frame.push(0x80 | opcode);
        match data.len() {
            n @ 0..=125 => frame.push(0x80 | n as u8),
            n @ 126..=65535 => { frame.push(0xfe); frame.extend((n as u16).to_be_bytes()); }
            n => { frame.push(0xff); frame.extend((n as u64).to_be_bytes()); }
        }
        frame.extend(mask);
        frame.extend(data.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.stream.write_all(&frame)
    }

    fn json(&mut self, value: Value) -> io::Result<()> {
        self.send(1, &mut serde_json::to_vec(&value)?)
    }

    fn receive(&mut self) -> io::Result<Value> {
        let mut message = Vec::new();
        let mut continuing = false;
        loop {
            let mut header = [0;2];
            self.read(&mut header)?;
            let opcode = header[0] & 15;
            let last = header[0] & 128 != 0;
            if header[0] & 0x70 != 0 || header[1] & 128 != 0 || (opcode >= 8 && (!last || header[1] > 125)) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let len = match header[1] {
                126 => { let mut b = [0;2]; self.read(&mut b)?; u16::from_be_bytes(b) as u64 }
                127 => { let mut b = [0;8]; self.read(&mut b)?; u64::from_be_bytes(b) }
                n => n as u64,
            };
            if len > (LIMIT - message.len()) as u64 { return Err(io::ErrorKind::InvalidData.into()); }
            let start = message.len();
            message.resize(start + len as usize, 0);
            self.read(&mut message[start..])?;
            match opcode {
                8 => return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "OBS が切断しました。認証設定を確認してください")),
                9 | 10 => {
                    if opcode == 9 { self.send(10, &mut message[start..])?; }
                    message.truncate(start);
                }
                0 | 1 if (opcode == 0) == continuing => {
                    if last { return serde_json::from_slice(&message).map_err(|_| io::ErrorKind::InvalidData.into()); }
                    continuing = true;
                }
                _ => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
    }
}

fn request(port: u16, password: Option<&str>, name: Option<&str>) -> io::Result<Vec<String>> {
    let mut socket = Socket::connect(port)?;
    let hello = socket.receive()?;
    if hello["op"] != 0 || hello["d"]["rpcVersion"].as_u64().unwrap_or(0) < 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut id = json!({"op":1,"d":{"rpcVersion":1,"eventSubscriptions":0}});
    let auth = &hello["d"]["authentication"];
    if !auth.is_null() {
        let password = password.ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "OBS 認証には SVVM_OBS_PASSWORD_FILE が必要です"))?;
        let salt = auth["salt"].as_str().ok_or(io::ErrorKind::InvalidData)?;
        let challenge = auth["challenge"].as_str().ok_or(io::ErrorKind::InvalidData)?;
        let secret = STANDARD.encode(Sha256::new().chain_update(password).chain_update(salt).finalize());
        id["d"]["authentication"] = STANDARD.encode(Sha256::new().chain_update(secret).chain_update(challenge).finalize()).into();
    }
    socket.json(id)?;
    let identified = socket.receive()?;
    if identified["op"] != 2 || identified["d"]["negotiatedRpcVersion"] != 1 { return Err(io::ErrorKind::PermissionDenied.into()); }
    let kind = if name.is_some() { "TriggerHotkeyByName" } else { "GetHotkeyList" };
    let mut command = json!({"op":6,"d":{"requestType":kind,"requestId":"svvm"}});
    if let Some(name) = name { command["d"]["requestData"] = json!({"hotkeyName":name}); }
    socket.json(command)?;
    let mut response = socket.receive()?;
    let _ = socket.send(8, &mut 1000u16.to_be_bytes());
    let d = &response["d"];
    if response["op"] != 7 || d["requestId"] != "svvm" || d["requestType"] != kind {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if d["requestStatus"]["result"] != true {
        let code = d["requestStatus"]["code"].as_u64().unwrap_or_default();
        return Err(io::Error::other(format!("OBS が {kind} を拒否しました (code {code})")));
    }
    if name.is_some() { return Ok(Vec::new()); }
    let mut names: Vec<String> = serde_json::from_value(response["d"]["responseData"]["hotkeys"].take())
        .map_err(|_| io::ErrorKind::InvalidData)?;
    if names.len() > 10000 || names.iter().any(|s| s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control)) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

pub(super) fn port() -> Result<u16, String> {
    match std::env::var_os("SVVM_OBS_PORT") {
        None => Ok(4455),
        Some(v) => v.to_str().and_then(|s| s.parse().ok()).filter(|p| *p != 0)
            .ok_or_else(|| "SVVM_OBS_PORT: 1〜65535 を指定してください".into()),
    }
}

pub(super) fn run(name: Option<&str>) -> Result<Vec<String>, String> {
    let port = port()?;
    let mut password = String::new();
    if let Some(path) = std::env::var_os("SVVM_OBS_PASSWORD_FILE") {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let file = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)
            .map_err(|_| "OBS パスワードファイルを開けません")?;
        let meta = file.metadata().map_err(|_| "OBS パスワードファイルを確認できません")?;
        if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 { return Err("OBS パスワードには所有者のみが読める通常ファイル (chmod 600) が必要です".into()); }
        file.take(4097).read_to_string(&mut password).map_err(|_| "OBS パスワードを読み取れません")?;
        if password.len() > 4096 || password.trim_end_matches(['\r','\n']).is_empty() { return Err("OBS パスワードの長さが不正です".into()); }
    }
    request(port, (!password.is_empty()).then(|| password.trim_end_matches(['\r','\n'])), name)
        .map_err(|e| format!("OBS 127.0.0.1:{port}: {e}"))
}

#[cfg(test)]
mod tests;
