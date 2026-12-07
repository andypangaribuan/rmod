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

pub fn healthcheck(port: i16) {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--healthcheck" {
        if port <= 0 {
            std::process::exit(1);
        }
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port as u16));
        let mut stream =
            std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(3)).unwrap_or_else(|_| std::process::exit(1));
        stream.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap_or_else(|_| std::process::exit(1));
        stream.set_write_timeout(Some(std::time::Duration::from_secs(3))).unwrap_or_else(|_| std::process::exit(1));

        use std::io::{Read, Write};
        let request = "GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        stream.write_all(request.as_bytes()).unwrap_or_else(|_| std::process::exit(1));

        let mut buf = Vec::with_capacity(1024);
        stream.take(4096).read_to_end(&mut buf).unwrap_or_else(|_| std::process::exit(1));
        let response = String::from_utf8_lossy(&buf);
        let status_line = response.lines().next().unwrap_or("");
        let is_200 = status_line.starts_with("HTTP/1.") && status_line.split_whitespace().nth(1) == Some("200");

        if is_200 {
            std::process::exit(0);
        } else {
            std::process::exit(1);
        }
    }
}

pub async fn grpc_healthcheck(port: i16) {
    let args: Vec<String> = std::env::args().collect();
    if args.len() > 1 && args[1] == "--healthcheck" {
        use tonic_health::pb::HealthCheckRequest;
        use tonic_health::pb::health_client::HealthClient;

        let addr = format!("http://127.0.0.1:{}", port);

        // Try to connect with a few retries as the server might be booting up
        let mut channel = None;
        for _ in 0..10 {
            if let Ok(endpoint) = tonic::transport::Endpoint::from_shared(addr.clone()) {
                let endpoint =
                    endpoint.connect_timeout(std::time::Duration::from_secs(2)).timeout(std::time::Duration::from_secs(3));
                if let Ok(ch) = endpoint.connect().await {
                    channel = Some(ch);
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }

        let channel = match channel {
            Some(ch) => ch,
            None => {
                eprintln!("healthcheck failed: could not connect to {} after 10 attempts", addr);
                std::process::exit(1);
            }
        };

        let mut client = HealthClient::new(channel);
        let request = tonic::Request::new(HealthCheckRequest { service: "".to_string() });

        match client.check(request).await {
            Ok(resp) => {
                use tonic_health::pb::health_check_response::ServingStatus;
                if resp.into_inner().status == ServingStatus::Serving as i32 {
                    std::process::exit(0);
                } else {
                    eprintln!("healthcheck failed: service status is not Serving");
                    std::process::exit(1);
                }
            }
            Err(e) => {
                eprintln!("healthcheck failed: {}", e);
                std::process::exit(1);
            }
        }
    }
}
