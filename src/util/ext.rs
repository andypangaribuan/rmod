/*
 * Copyright (c) 2026.
 * Created by Andy Pangaribuan (iam.pangaribuan@gmail.com)
 * https://github.com/apangaribuan
 *
 * This product is protected by copyright and distributed under
 * licenses restricting copying, distribution and decompilation.
 * All Rights Reserved.
 */

pub fn sleep() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 {
        let cmd = args[1].to_lowercase();
        if cmd == "--sleep" {
            let sec_str = if args.len() > 2 { &args[2] } else { "30s" };
            let duration = crate::time::to_duration(sec_str);
            println!("🔥 [sleep] duration {:?}...", duration);
            std::thread::sleep(duration);
            std::process::exit(0);
        }
    }
}

pub(crate) fn check_rest_health(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)) else {
        return false;
    };
    if stream.set_read_timeout(Some(std::time::Duration::from_secs(3))).is_err()
        || stream.set_write_timeout(Some(std::time::Duration::from_secs(3))).is_err()
    {
        return false;
    }

    use std::io::{Read, Write};
    let request = "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    if stream.write_all(request.as_bytes()).is_err() {
        return false;
    }

    let mut buf = Vec::with_capacity(1024);
    if stream.take(4096).read_to_end(&mut buf).is_err() {
        return false;
    }
    let response = String::from_utf8_lossy(&buf);
    let status_line = response.lines().next().unwrap_or("");
    status_line.starts_with("HTTP/1.") && status_line.split_whitespace().nth(1) == Some("200")
}

pub fn healthcheck(port: u16) {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--healthcheck" {
        if check_rest_health(port) {
            std::process::exit(0);
        } else {
            std::process::exit(1);
        }
    }
}

pub(crate) async fn check_grpc_health(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    use tonic_health::pb::HealthCheckRequest;
    use tonic_health::pb::health_client::HealthClient;

    let addr = format!("http://127.0.0.1:{}", port);

    // Try to connect with a few retries as the server might be booting up
    let mut channel = None;
    for _ in 0..10 {
        if let Ok(endpoint) = tonic::transport::Endpoint::from_shared(addr.clone()) {
            let endpoint = endpoint.connect_timeout(std::time::Duration::from_secs(2)).timeout(std::time::Duration::from_secs(3));
            if let Ok(ch) = endpoint.connect().await {
                channel = Some(ch);
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }

    let Some(channel) = channel else {
        eprintln!("healthcheck failed: could not connect to {} after 10 attempts", addr);
        return false;
    };

    let mut client = HealthClient::new(channel);
    let request = tonic::Request::new(HealthCheckRequest { service: "".to_string() });

    match client.check(request).await {
        Ok(resp) => {
            use tonic_health::pb::health_check_response::ServingStatus;
            if resp.into_inner().status == ServingStatus::Serving as i32 {
                true
            } else {
                eprintln!("healthcheck failed: service status is not Serving");
                false
            }
        }
        Err(e) => {
            eprintln!("healthcheck failed: {}", e);
            false
        }
    }
}

pub async fn grpc_healthcheck(port: u16) {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--healthcheck" {
        if check_grpc_health(port).await {
            std::process::exit(0);
        } else {
            std::process::exit(1);
        }
    }
}
