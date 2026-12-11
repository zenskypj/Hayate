use std::io::Write;
use std::process::Command;

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
use std::process::Stdio;

fn command() -> Command {
    Command::new(env!("CARGO_BIN_EXE_hayate"))
}

fn archive() -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, source) in [
        (
            "manifest.json",
            r#"{"manifest_version":3,"name":"test","version":"1","background":{"service_worker":"worker.js"}}"#,
        ),
        (
            "worker.js",
            "console.log(browser.runtime.getManifest().name, chrome.runtime.getURL('icon.png')); browser.runtime.getPlatformInfo().then(info => console.log(info.os)); chrome.runtime.getPlatformInfo(info => console.log(info.arch));",
        ),
    ] {
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        archive.start_file(name, options).unwrap();
        archive.write_all(source.as_bytes()).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

#[test]
fn inspects_zip_and_crx_packages_without_executing_scripts() {
    let directory = tempfile::tempdir().unwrap();
    let xpi = directory.path().join("test.xpi");
    let crx = directory.path().join("test.crx");
    let archive = archive();
    std::fs::write(&xpi, &archive).unwrap();
    let mut wrapped = b"Cr24\x03\0\0\0\x01\0\0\0\0".to_vec();
    wrapped.extend(&archive);
    std::fs::write(&crx, wrapped).unwrap();
    for path in [xpi, crx] {
        let output = command()
            .arg("--inspect-extension")
            .arg(path)
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        let manifest: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(manifest["name"], "test");
    }
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
#[test]
fn runs_html_and_extension_background_in_the_isolated_worker() {
    let mut process = command()
        .args(["--sandbox", "--run-html", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process.stdin.take().unwrap().write_all(
        b"<!doctype html><p></p><script>document.querySelector('p').textContent='from worker';</script>",
    ).unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(output.status.success(), "{:?}", output);
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("from worker")
    );

    let directory = tempfile::tempdir().unwrap();
    let xpi = directory.path().join("test.xpi");
    std::fs::write(&xpi, archive()).unwrap();
    let output = command().arg("--run-extension").arg(xpi).output().unwrap();
    assert!(output.status.success(), "{:?}", output);
    let log = String::from_utf8(output.stdout).unwrap();
    assert!(
        log.starts_with("test moz-extension://"),
        "unexpected extension output: {log}"
    );
    let lines = log.lines().collect::<Vec<_>>();
    assert!(lines[0].ends_with("/icon.png"));
    assert_eq!(lines[1], if cfg!(windows) { "win" } else { "linux" });
    assert_eq!(lines[2], "x86-64");

    std::fs::write(
        directory.path().join("manifest.json"),
        r#"{"manifest_version":2,"name":"test","version":"1","background":{"scripts":["../outside.js"]}}"#,
    ).unwrap();
    let output = command()
        .arg("--run-extension")
        .arg(directory.path())
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
#[test]
fn network_image_is_decoded_in_the_cli_worker() {
    use image::ImageEncoder as _;

    let fixture = image::RgbImage::from_fn(24, 24, |x, y| {
        if (2..22).contains(&x) && (2..22).contains(&y) {
            image::Rgb([0, 200, 255])
        } else {
            image::Rgb([255, 255, 255])
        }
    });
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(fixture.as_raw(), 24, 24, image::ExtendedColorType::Rgb8)
        .unwrap();
    check_network_image("image/png", png);
    check_network_image(
        "image/svg+xml",
        br##"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
        <svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><path fill="#00c8ff" d="M2 2h20v20H2z"/></svg>"##.to_vec(),
    );
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
fn check_network_image(content_type: &'static str, payload: Vec<u8>) {
    use std::{io::Read, net::TcpListener};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/image", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        connection
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut buffer = [0; 2048];
        let _ = connection.read(&mut buffer).unwrap();
        write!(connection, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", payload.len()).unwrap();
        connection.write_all(&payload).unwrap();
    });
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("render.png");
    let output = command()
        .args(["--render-url", &url])
        .arg(&file)
        .args(["300", "300"])
        .output()
        .unwrap();
    server.join().unwrap();
    assert!(output.status.success(), "{output:?}");
    let image = image::open(file).unwrap().into_rgb8();
    assert!(
        image
            .pixels()
            .any(|pixel| pixel[2] > 200 && pixel[1] > 160 && pixel[0] < 60)
    );
}

#[cfg(any(windows, all(target_os = "linux", target_arch = "x86_64")))]
#[test]
fn network_stylesheets_are_processed_before_images_and_large_sheets_are_applied() {
    use std::{
        io::{BufRead, BufReader},
        net::{TcpListener, TcpStream},
    };

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let url = format!("http://{address}/");
    let server = std::thread::spawn(move || {
        let stylesheet = format!(
            "/*{}*/html {{background:#097042}}",
            "a".repeat(3 * 1024 * 1024)
        );
        let mut paths = Vec::new();
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut stream);
            let mut first_line = String::new();
            if reader.read_line(&mut first_line).unwrap() == 0 {
                break;
            }
            let path = first_line.split_whitespace().nth(1).unwrap();
            paths.push(path.to_owned());
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            let (status, content_type, body) = match path {
                "/" => (
                    "200 OK",
                    "text/html",
                    r#"<!doctype html><img src="/image.png"><link rel="stylesheet" href="/large.css">"#,
                ),
                "/large.css" => ("200 OK", "text/css", stylesheet.as_str()),
                _ => ("404 Not Found", "text/plain", ""),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len(),
            )
            .unwrap();
        }
        paths
    });
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("render.png");
    let output = command()
        .args(["--render-url", &url])
        .arg(&file)
        .args(["300", "300"])
        .output()
        .unwrap();
    let _ = TcpStream::connect(address);
    assert!(output.status.success(), "{output:?}");
    let paths = server.join().unwrap();
    assert_eq!(paths, ["/", "/large.css", "/image.png"]);
    let image = image::open(file).unwrap().into_rgb8();
    assert_eq!(image.get_pixel(150, 150).0, [9, 112, 66]);
}
