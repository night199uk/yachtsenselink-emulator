use std::env;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::unix::io::{AsRawFd, FromRawFd};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const MDNS_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_PORT: u16 = 5353;
const DEFAULT_IP: &str = "198.18.0.1";
const DEFAULT_HTTP_PORT: u16 = 7777;
const DEFAULT_INSTANCE: &str = "YachtSense Link";
const DEFAULT_HOST: &str = "yachtsense-link";

fn main() {
    let mut ip: Ipv4Addr = DEFAULT_IP.parse().unwrap();
    let mut http_port: u16 = DEFAULT_HTTP_PORT;
    let mut http_bind: Ipv4Addr = Ipv4Addr::UNSPECIFIED;
    let mut instance: String = DEFAULT_INSTANCE.to_string();
    let mut host: String = DEFAULT_HOST.to_string();
    let mut txt: Vec<String> = vec![
        "id=E70640".to_string(),
        "model=YachtSense Link".to_string(),
        "version=5.30".to_string(),
        "mac=02:59:53:4c:00:01".to_string(),
    ];
    let mut announce_secs: u64 = 20;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return;
            }
            "--ip" => {
                let v = args
                    .next()
                    .unwrap_or_else(|| die("--ip requires an IPv4 address"));
                ip = v.parse().unwrap_or_else(|_| die("invalid --ip"));
            }
            "--http-port" => {
                let v = args
                    .next()
                    .unwrap_or_else(|| die("--http-port requires a port"));
                http_port = v.parse().unwrap_or_else(|_| die("invalid --http-port"));
            }
            "--http-bind" => {
                let v = args
                    .next()
                    .unwrap_or_else(|| die("--http-bind requires an IPv4 address"));
                http_bind = v.parse().unwrap_or_else(|_| die("invalid --http-bind"));
            }
            "--instance" => {
                instance = args
                    .next()
                    .unwrap_or_else(|| die("--instance requires a name"));
            }
            "--host" => {
                host = args
                    .next()
                    .unwrap_or_else(|| die("--host requires a host label"));
            }
            "--txt" => {
                let v = args
                    .next()
                    .unwrap_or_else(|| die("--txt requires key=value"));
                let key = v.split('=').next().unwrap_or("").to_ascii_lowercase();
                if key.is_empty() {
                    die("--txt requires key=value");
                }
                txt.retain(|s| s.split('=').next().unwrap_or("").to_ascii_lowercase() != key);
                txt.push(v);
            }
            "--announce" => {
                let v = args
                    .next()
                    .unwrap_or_else(|| die("--announce requires seconds"));
                announce_secs = v.parse().unwrap_or_else(|_| die("invalid --announce"));
            }
            _ => {
                eprintln!("unknown argument: {arg}");
                print_help();
                std::process::exit(2);
            }
        }
    }

    if host.ends_with(".local") {
        host.truncate(host.len() - 6);
    }
    let host = host.trim_end_matches('.').to_string();
    let instance = instance.trim_end_matches('.').to_string();
    if instance.is_empty() || host.is_empty() {
        die("instance and host must not be empty");
    }

    println!("YachtSense Link emulator");
    println!("  advertised IPv4 : {ip}");
    println!("  mDNS service    : _http._tcp.local");
    println!("  instance        : {instance}");
    println!("  host            : {host}.local");
    println!("  TXT             : {}", txt.join(", "));
    println!("  HTTP            : http://{ip}:{http_port}/ (bind {http_bind}:{http_port})");
    println!("  press Ctrl-C to stop");

    let http_txt = txt.clone();
    let http_instance = instance.clone();
    let http_ip = ip;
    let http_handle =
        thread::spawn(move || run_http(http_bind, http_port, http_txt, http_instance, http_ip));

    let mdns_handle = {
        let txt = txt.clone();
        let instance = instance.clone();
        let host = host.clone();
        thread::spawn(move || run_mdns(ip, http_port, &instance, &host, &txt, announce_secs))
    };

    let _ = http_handle.join();
    let _ = mdns_handle.join();
}

fn die(msg: &str) -> ! {
    eprintln!("error: {msg}");
    std::process::exit(2);
}

fn print_help() {
    println!("yachtsenselink-emulator - minimal YachtSense Link default-route/provider emulator\n");
    println!("Usage: yachtsenselink-emulator [OPTIONS]\n");
    println!("Options:");
    println!("  --ip <IPv4>          IPv4 advertised in mDNS (default: {DEFAULT_IP})");
    println!("  --http-port <PORT>   TCP port for HTTP server (default: {DEFAULT_HTTP_PORT})");
    println!("  --http-bind <IPv4>   Local bind address for HTTP (default: 0.0.0.0)");
    println!("  --instance <NAME>    mDNS service instance name (default: \"{DEFAULT_INSTANCE}\")");
    println!("  --host <LABEL>       mDNS host label without .local (default: {DEFAULT_HOST})");
    println!("  --txt <KEY=VALUE>    Add/replace a TXT record (defaults: id=E70640, model=YachtSense Link,");
    println!("                       version=5.30, mac=02:59:53:4c:00:01)");
    println!("  --announce <SECS>    Periodic mDNS announcement interval (default: 20)");
    println!("  -h, --help           Show this help");
}

// ---------------------------------------------------------------------------
// HTTP server
// ---------------------------------------------------------------------------

fn run_http(bind: Ipv4Addr, port: u16, txt: Vec<String>, instance: String, ip: Ipv4Addr) {
    let addr = SocketAddr::from((bind, port));
    let listener = match TcpListener::bind(addr) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("http: failed to bind {addr}: {e}");
            return;
        }
    };
    eprintln!("http: listening on {addr}");
    let state = Arc::new(HttpState {
        txt,
        instance,
        ip,
        port,
    });
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let state = Arc::clone(&state);
                thread::spawn(move || {
                    let _ = handle_http(stream, &state);
                });
            }
            Err(e) => eprintln!("http: accept failed: {e}"),
        }
    }
}

struct HttpState {
    txt: Vec<String>,
    instance: String,
    ip: Ipv4Addr,
    port: u16,
}

fn handle_http(mut stream: TcpStream, state: &HttpState) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_nodelay(true);
    let mut buf = [0u8; 8192];
    let mut req = Vec::new();
    loop {
        let n = stream.read(&mut buf)?;
        if n == 0 {
            break;
        }
        req.extend_from_slice(&buf[..n]);
        if req.windows(4).any(|w| w == b"\r\n\r\n") || req.len() >= 8192 {
            break;
        }
    }
    if req.is_empty() {
        return Ok(());
    }
    let line = String::from_utf8_lossy(&req);
    let first = line.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let target = parts.next().unwrap_or("/");
    let path = target.split('?').next().unwrap_or("/");

    let body = match path {
        "/" => format!(
            "{{\"service\":\"YachtSense Link\",\"id\":\"E70640\",\"status\":\"ok\",\"ip\":\"{}\",\"port\":{},\"instance\":\"{}\"}}",
            state.ip, state.port, escape_json(&state.instance)
        ),
        "/api/status" | "/status" | "/health" | "/healthz" => format!(
            "{{\"status\":\"ok\",\"internet\":true,\"role\":\"router\",\"id\":\"E70640\",\"ip\":\"{}\",\"port\":{}}}",
            state.ip, state.port
        ),
        "/api/device" | "/api/info" | "/api/version" => format!(
            "{{\"product\":\"YachtSense Link\",\"id\":\"E70640\",\"model\":\"E70640\",\"software\":\"V5.30\",\"serial\":\"YSL-EMU-0001\",\"ip\":\"{}\",\"txt\":[{}]}}",
            state.ip,
            state
                .txt
                .iter()
                .map(|t| format!("\"{}\"", escape_json(t)))
                .collect::<Vec<_>>()
                .join(",")
        ),
        "/api/diagnostics" | "/diagnostics" => format!(
            "{{\"status\":\"ok\",\"serial\":\"YSL-EMU-0001\",\"productId\":\"E70640\",\"ip\":\"{}\",\"wan\":\"up\",\"lan\":\"up\"}}",
            state.ip
        ),
        _ => format!(
            "{{\"status\":\"ok\",\"service\":\"YachtSense Link\",\"id\":\"E70640\",\"path\":\"{}\"}}",
            escape_json(path)
        ),
    };

    let headers = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nServer: YachtSense-Link-Emulator\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes())?;
    if !method.eq_ignore_ascii_case("HEAD") {
        stream.write_all(body.as_bytes())?;
    }
    stream.flush()
}

fn escape_json(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// mDNS responder
// ---------------------------------------------------------------------------

fn run_mdns(
    ip: Ipv4Addr,
    port: u16,
    instance: &str,
    host: &str,
    txt: &[String],
    announce_secs: u64,
) {
    let socket = match bind_mdns_socket() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("mdns: failed to open UDP 5353: {e}");
            return;
        }
    };
    let group = MDNS_ADDR;
    if let Err(e) = socket.join_multicast_v4(&group, &ip) {
        eprintln!("mdns: warning: join_multicast_v4 on {ip}: {e}");
    }
    let _ = socket.set_multicast_loop_v4(true);
    let _ = socket.set_multicast_ttl_v4(255);
    set_multicast_if(&socket, ip);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(1000)));
    eprintln!("mdns: listening on {group}:{MDNS_PORT} (interface {ip})");

    let service = "_http._tcp.local".to_string();
    let instance_full = format!("{instance}.{service}");
    let host_full = format!("{host}.local");

    let announce = build_all_announcement(ip, port, &instance_full, &host_full, txt, &service);
    let multicast: SocketAddr = (MDNS_ADDR, MDNS_PORT).into();
    send_quiet(&socket, &announce, multicast);
    eprintln!("mdns: announced {} on {}", instance_full, host_full);
    let mut last_announce = Instant::now();
    let announce_every = Duration::from_secs(announce_secs.max(1));

    let mut buf = [0u8; 4096];
    loop {
        match socket.recv_from(&mut buf) {
            Ok((n, from)) => {
                if n >= 12 {
                    if let Some((id, questions)) = parse_query(&buf[..n]) {
                        if questions.is_empty() {
                            continue;
                        }
                        let mut want_all = false;
                        let mut want_ptr = false;
                        let mut want_srv = false;
                        let mut want_txt = false;
                        let mut want_a = false;
                        let mut want_service_enum = false;
                        let mut unicast = from.port() != MDNS_PORT;
                        for q in &questions {
                            let name = q.name.to_ascii_lowercase();
                            let qtype = q.qtype;
                            let qclass = q.qclass;
                            if (qclass & 0x8000) != 0 {
                                unicast = true;
                            }
                            let class = qclass & 0x7fff;
                            if class != 1 && class != 255 {
                                continue;
                            }
                            if name == "_services._dns-sd._udp.local"
                                && (qtype == 12 || qtype == 255)
                            {
                                want_service_enum = true;
                            } else if name == service && (qtype == 12 || qtype == 255) {
                                want_ptr = true;
                                if qtype == 255 {
                                    want_all = true;
                                }
                            } else if name == instance_full.to_ascii_lowercase() {
                                match qtype {
                                    255 => want_all = true,
                                    33 => want_srv = true,
                                    16 => want_txt = true,
                                    _ => {}
                                }
                            } else if name == host_full.to_ascii_lowercase()
                                && (qtype == 1 || qtype == 255)
                            {
                                want_a = true;
                            }
                        }
                        if want_all {
                            want_ptr = true;
                            want_srv = true;
                            want_txt = true;
                            want_a = true;
                        }
                        if !(want_service_enum || want_ptr || want_srv || want_txt || want_a) {
                            continue;
                        }
                        let resp = build_response(
                            id,
                            ip,
                            port,
                            &instance_full,
                            &host_full,
                            txt,
                            &service,
                            want_service_enum,
                            want_ptr,
                            want_srv,
                            want_txt,
                            want_a,
                        );
                        if unicast {
                            send_quiet(&socket, &resp, from);
                        } else {
                            send_quiet(&socket, &resp, multicast);
                            // Also send unicast to the querier; harmless and helps some resolvers.
                            if from.ip() != std::net::IpAddr::V4(ip) {
                                send_quiet(&socket, &resp, from);
                            }
                        }
                    }
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => {
                eprintln!("mdns: recv error: {e}");
                thread::sleep(Duration::from_millis(200));
            }
        }
        if last_announce.elapsed() >= announce_every {
            send_quiet(&socket, &announce, multicast);
            last_announce = Instant::now();
        }
    }
}

fn set_multicast_if(socket: &UdpSocket, ip: Ipv4Addr) {
    // IPPROTO_IP=0, IP_MULTICAST_IF=32 on Linux (asm-generic).
    const IPPROTO_IP: i32 = 0;
    const IP_MULTICAST_IF: i32 = 32;
    extern "C" {
        fn setsockopt(fd: i32, level: i32, optname: i32, optval: *const u8, optlen: u32) -> i32;
    }
    let octets = ip.octets();
    unsafe {
        let _ = setsockopt(
            socket.as_raw_fd(),
            IPPROTO_IP,
            IP_MULTICAST_IF,
            octets.as_ptr(),
            4,
        );
    }
}

fn send_quiet(socket: &UdpSocket, data: &[u8], to: SocketAddr) {
    if let Err(e) = socket.send_to(data, to) {
        eprintln!("mdns: send to {to} failed: {e}");
    }
}

fn bind_mdns_socket() -> std::io::Result<UdpSocket> {
    // Linux socket constants (aarch64/x86_64 are asm-generic values).
    const AF_INET: i32 = 2;
    const SOCK_DGRAM: i32 = 2;
    const SOL_SOCKET: i32 = 1;
    const SO_REUSEADDR: i32 = 2;
    const SO_REUSEPORT: i32 = 15;

    #[repr(C)]
    struct SockaddrIn {
        sin_family: u16,
        sin_port: u16,
        sin_addr: u32,
        sin_zero: [u8; 8],
    }
    extern "C" {
        fn socket(domain: i32, ty: i32, protocol: i32) -> i32;
        fn setsockopt(fd: i32, level: i32, optname: i32, optval: *const u8, optlen: u32) -> i32;
        fn bind(fd: i32, addr: *const SockaddrIn, len: u32) -> i32;
        fn close(fd: i32) -> i32;
    }

    let fd = unsafe { socket(AF_INET, SOCK_DGRAM, 0) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let one: i32 = 1;
    unsafe {
        let one_bytes = one.to_ne_bytes();
        let _ = setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, one_bytes.as_ptr(), 4);
        let _ = setsockopt(fd, SOL_SOCKET, SO_REUSEPORT, one_bytes.as_ptr(), 4);
    }
    let addr = SockaddrIn {
        sin_family: AF_INET as u16,
        sin_port: MDNS_PORT.to_be(),
        sin_addr: 0,
        sin_zero: [0; 8],
    };
    let rc = unsafe { bind(fd, &addr, std::mem::size_of::<SockaddrIn>() as u32) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        unsafe {
            close(fd);
        }
        return Err(err);
    }
    Ok(unsafe { UdpSocket::from_raw_fd(fd) })
}

#[derive(Debug)]
struct Question {
    name: String,
    qtype: u16,
    qclass: u16,
}

fn parse_query(data: &[u8]) -> Option<(u16, Vec<Question>)> {
    if data.len() < 12 {
        return None;
    }
    // Only standard queries (QR=0) are interesting. Ignore responses.
    let flags = u16::from_be_bytes([data[2], data[3]]);
    if (flags & 0x8000) != 0 {
        return None;
    }
    let id = u16::from_be_bytes([data[0], data[1]]);
    let qd = u16::from_be_bytes([data[4], data[5]]);
    let mut pos = 12usize;
    let mut questions = Vec::new();
    for _ in 0..qd {
        let (name, next) = read_name(data, pos)?;
        pos = next;
        if pos + 4 > data.len() {
            return None;
        }
        let qtype = u16::from_be_bytes([data[pos], data[pos + 1]]);
        let qclass = u16::from_be_bytes([data[pos + 2], data[pos + 3]]);
        pos += 4;
        questions.push(Question {
            name,
            qtype,
            qclass,
        });
    }
    Some((id, questions))
}

fn read_name(data: &[u8], start: usize) -> Option<(String, usize)> {
    let mut pos = start;
    let mut end = start;
    let mut jumped = false;
    let mut labels = Vec::new();
    let mut hops = 0;
    loop {
        if pos >= data.len() {
            return None;
        }
        let len = data[pos];
        if len == 0 {
            pos += 1;
            if !jumped {
                end = pos;
            }
            break;
        }
        if (len & 0xc0) == 0xc0 {
            if pos + 1 >= data.len() {
                return None;
            }
            let ptr = (((len & 0x3f) as usize) << 8) | data[pos + 1] as usize;
            if !jumped {
                end = pos + 2;
                jumped = true;
            }
            pos = ptr;
            hops += 1;
            if hops > 32 {
                return None;
            }
        } else if (len & 0xc0) != 0 {
            return None;
        } else {
            let l = len as usize;
            pos += 1;
            if pos + l > data.len() {
                return None;
            }
            labels.push(String::from_utf8_lossy(&data[pos..pos + l]).to_string());
            pos += l;
            if !jumped {
                end = pos;
            }
        }
    }
    Some((labels.join("."), end))
}

fn encode_name(out: &mut Vec<u8>, name: &str) {
    let name = name.trim_end_matches('.');
    for label in name.split('.') {
        if label.is_empty() {
            continue;
        }
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out.push(0);
}

fn push_rr(out: &mut Vec<u8>, name: &str, rtype: u16, class: u16, ttl: u32, rdata: &[u8]) {
    encode_name(out, name);
    out.extend_from_slice(&rtype.to_be_bytes());
    out.extend_from_slice(&class.to_be_bytes());
    out.extend_from_slice(&ttl.to_be_bytes());
    out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
    out.extend_from_slice(rdata);
}

fn rdata_ptr(target: &str) -> Vec<u8> {
    let mut v = Vec::new();
    encode_name(&mut v, target);
    v
}

fn rdata_srv(port: u16, target: &str) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&0u16.to_be_bytes()); // priority
    v.extend_from_slice(&0u16.to_be_bytes()); // weight
    v.extend_from_slice(&port.to_be_bytes());
    encode_name(&mut v, target);
    v
}

fn rdata_txt(entries: &[String]) -> Vec<u8> {
    let mut v = Vec::new();
    if entries.is_empty() {
        v.push(0);
        return v;
    }
    for entry in entries {
        let bytes = entry.as_bytes();
        let len = bytes.len().min(255);
        v.push(len as u8);
        v.extend_from_slice(&bytes[..len]);
    }
    v
}

fn rdata_a(ip: Ipv4Addr) -> Vec<u8> {
    ip.octets().to_vec()
}

fn build_records(
    ip: Ipv4Addr,
    port: u16,
    instance_full: &str,
    host_full: &str,
    txt: &[String],
    service: &str,
) -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut ptr = Vec::new();
    push_rr(&mut ptr, service, 12, 1, 120, &rdata_ptr(instance_full));

    let mut srv = Vec::new();
    push_rr(
        &mut srv,
        instance_full,
        33,
        0x8001,
        120,
        &rdata_srv(port, host_full),
    );

    let mut txt_rr = Vec::new();
    push_rr(&mut txt_rr, instance_full, 16, 0x8001, 120, &rdata_txt(txt));

    let mut a = Vec::new();
    push_rr(&mut a, host_full, 1, 0x8001, 120, &rdata_a(ip));
    (ptr, srv, txt_rr, a)
}

fn build_all_announcement(
    ip: Ipv4Addr,
    port: u16,
    instance_full: &str,
    host_full: &str,
    txt: &[String],
    service: &str,
) -> Vec<u8> {
    let (ptr, srv, txt_rr, a) = build_records(ip, port, instance_full, host_full, txt, service);
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_be_bytes()); // ID 0
    out.extend_from_slice(&0x8400u16.to_be_bytes()); // response, authoritative
    out.extend_from_slice(&0u16.to_be_bytes()); // QD
    out.extend_from_slice(&4u16.to_be_bytes()); // AN
    out.extend_from_slice(&0u16.to_be_bytes()); // NS
    out.extend_from_slice(&0u16.to_be_bytes()); // AR
    out.extend_from_slice(&ptr);
    out.extend_from_slice(&srv);
    out.extend_from_slice(&txt_rr);
    out.extend_from_slice(&a);
    out
}

#[allow(clippy::too_many_arguments)]
fn build_response(
    id: u16,
    ip: Ipv4Addr,
    port: u16,
    instance_full: &str,
    host_full: &str,
    txt: &[String],
    service: &str,
    service_enum: bool,
    want_ptr: bool,
    want_srv: bool,
    want_txt: bool,
    want_a: bool,
) -> Vec<u8> {
    let (ptr, srv, txt_rr, a) = build_records(ip, port, instance_full, host_full, txt, service);
    let mut answers: Vec<Vec<u8>> = Vec::new();
    let mut additionals: Vec<Vec<u8>> = Vec::new();
    if service_enum {
        // DNS-SD service enumeration
        let mut enum_rr = Vec::new();
        push_rr(
            &mut enum_rr,
            "_services._dns-sd._udp.local",
            12,
            1,
            120,
            &rdata_ptr(service),
        );
        answers.push(enum_rr);
    } else if want_ptr {
        answers.push(ptr.clone());
        if want_srv || !want_a && !want_txt {
            additionals.push(srv.clone());
            additionals.push(txt_rr.clone());
        }
        additionals.push(a.clone());
    } else {
        if want_srv {
            answers.push(srv.clone());
        }
        if want_txt {
            answers.push(txt_rr.clone());
        }
        if want_a {
            answers.push(a.clone());
        }
        if want_srv || want_txt {
            additionals.push(a.clone());
        }
    }
    if answers.is_empty() {
        answers.push(ptr.clone());
        additionals.push(srv.clone());
        additionals.push(txt_rr.clone());
        additionals.push(a.clone());
    }

    let mut out = Vec::new();
    // mDNS responses on multicast normally use ID 0. For unicast replies, echoing
    // the query ID is also acceptable; use 0 consistently.
    let _ = id;
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0x8400u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // QD
    out.extend_from_slice(&(answers.len() as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // NS
    out.extend_from_slice(&(additionals.len() as u16).to_be_bytes());
    for rr in answers {
        out.extend_from_slice(&rr);
    }
    for rr in additionals {
        out.extend_from_slice(&rr);
    }
    out
}
