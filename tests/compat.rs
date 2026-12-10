use std::process::Command;

fn render(html: &str, width: u32, height: u32) -> image::RgbImage {
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("page.html");
    let output = directory.path().join("page.png");
    std::fs::write(&source, html).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_hayate"))
        .arg("--render-html")
        .arg(&source)
        .arg(&output)
        .arg(width.to_string())
        .arg(height.to_string())
        .status()
        .unwrap();
    assert!(status.success());
    image::open(output).unwrap().into_rgb8()
}

#[test]
fn rounded_gradient_and_opacity_are_painted() {
    let image = render(
        r##"<!doctype html><style>
          body { margin: 0 }
          div { display: block }
          .a { width: 120px; height: 80px; background: #e33; border-radius: 20px }
          .b { width: 200px; height: 60px; background: linear-gradient(90deg, #f00, #00f) }
          .c { width: 100px; height: 40px; background: #000; opacity: .5 }
        </style><div class=a></div><div class=b></div><div class=c></div>"##,
        320,
        200,
    );
    assert_eq!(image.get_pixel(1, 1), &image::Rgb([255, 255, 255]));
    assert_eq!(image.get_pixel(60, 40), &image::Rgb([238, 51, 51]));
    let left = image.get_pixel(2, 110);
    let right = image.get_pixel(197, 110);
    assert!(left[0] > 200 && left[2] < 50, "{left:?}");
    assert!(right[2] > 200 && right[0] < 50, "{right:?}");
    assert_eq!(image.get_pixel(50, 160), &image::Rgb([127, 127, 127]));
}

#[test]
fn canvas_paths_rectangles_and_dimension_resets_are_rendered() {
    let image = render(
        r##"
        <!doctype html><style>body { margin: 0 } canvas { width: 80px; aspect-ratio: 1 }</style>
        <canvas id="canvas" width="40" height="20"></canvas>
        <script>
          const canvas = document.getElementById("canvas");
          const g = canvas.getContext("2d");
          g.fillStyle = "red";
          g.fillRect(0, 0, 40, 20);
          canvas.height = 40;
          g.fillStyle = "blue";
          g.beginPath();
          g.arc(20, 20, 14, 0, Math.PI * 2);
          g.fill();
          g.clearRect(18, 18, 4, 4);
          g.strokeStyle = "#00ff00";
          g.lineWidth = 2;
          g.beginPath();
          g.moveTo(7, 35);
          g.lineTo(33, 35);
          g.stroke();
        </script>
        "##,
        100,
        100,
    );
    assert_eq!(image.get_pixel(10, 10), &image::Rgb([255, 255, 255]));
    assert_eq!(image.get_pixel(40, 25), &image::Rgb([0, 0, 255]));
    assert_eq!(image.get_pixel(40, 40), &image::Rgb([255, 255, 255]));
    assert_eq!(image.get_pixel(40, 70), &image::Rgb([0, 255, 0]));
}
