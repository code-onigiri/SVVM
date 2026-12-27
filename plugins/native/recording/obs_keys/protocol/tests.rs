use super::*;
use std::{net::TcpListener, thread};

fn read_client(stream: &mut TcpStream, opcode: u8) -> Vec<u8> {
    let mut header = [0;2];
    stream.read_exact(&mut header).unwrap();
    assert_eq!(header[0], 128 | opcode);
    assert_ne!(header[1] & 128, 0);
    let len = match header[1] & 127 {
        126 => { let mut b = [0;2]; stream.read_exact(&mut b).unwrap(); u16::from_be_bytes(b) as usize }
        n => n as usize,
    };
    let mut mask = [0;4];
    stream.read_exact(&mut mask).unwrap();
    let mut data = vec![0;len];
    stream.read_exact(&mut data).unwrap();
    for (i, byte) in data.iter_mut().enumerate() { *byte ^= mask[i % 4]; }
    data
}

fn reply(stream: &mut TcpStream, value: Value) {
    let data = serde_json::to_vec(&value).unwrap();
    if data.len() <= 125 {
        stream.write_all(&[129, data.len() as u8]).unwrap();
    } else {
        stream.write_all(&[129,126]).unwrap();
        stream.write_all(&(data.len() as u16).to_be_bytes()).unwrap();
    }
    stream.write_all(&data).unwrap();
}

#[test]
fn authenticated_obs_v5_loopback_lists_and_triggers_exact_name() {
    assert_eq!(accept("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        for (kind, ok) in [("GetHotkeyList",true), ("TriggerHotkeyByName",true), ("TriggerHotkeyByName",false)] {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(TIMEOUT)).unwrap();
            let mut header = Vec::new();
            while !header.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                header.push(byte[0]);
            }
            let header = String::from_utf8(header).unwrap();
            let key = header.lines().find_map(|line| line.strip_prefix("Sec-WebSocket-Key: ")).unwrap();
            assert_eq!(STANDARD.decode(key).unwrap().len(),16);
            write!(stream, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n", accept(key)).unwrap();
            stream.write_all(&[137,1,42]).unwrap();
            assert_eq!(read_client(&mut stream,10),[42]);
            reply(&mut stream, json!({"op":0,"d":{"obsWebSocketVersion":"5.5.0","rpcVersion":1,"authentication":{"salt":"salt","challenge":"challenge"}}}));
            let id: Value = serde_json::from_slice(&read_client(&mut stream,1)).unwrap();
            assert_eq!(id, json!({"op":1,"d":{"rpcVersion":1,"eventSubscriptions":0,"authentication":"EabUNw4z9EKKpEOC0yvqBO8dJPSIcTb82eo+adWKOvk="}}));
            reply(&mut stream, json!({"op":2,"d":{"negotiatedRpcVersion":1}}));
            let req: Value = serde_json::from_slice(&read_client(&mut stream,1)).unwrap();
            assert_eq!(req["op"],6);
            assert_eq!(req["d"]["requestType"],kind);
            if kind == "TriggerHotkeyByName" { assert_eq!(req["d"]["requestData"],json!({"hotkeyName":"OBS.StartRecording"})); }
            reply(&mut stream, json!({"op":7,"d":{"requestId":req["d"]["requestId"],"requestType":kind,
                "requestStatus":{"result":ok,"code":if ok {100} else {600}},
                "responseData":{"hotkeys":["OBS.StopRecording","OBS.StartRecording"]}}}));
        }
    });
    let names = request(port, Some("pass"), None).unwrap();
    assert_eq!(names, ["OBS.StartRecording","OBS.StopRecording"]);
    request(port, Some("pass"), Some(&names[0])).unwrap();
    assert!(request(port, Some("pass"), Some(&names[0])).unwrap_err().to_string().contains("600"));
    server.join().unwrap();
}
