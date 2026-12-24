(() => {
  const sky = document.getElementById("flight");
  const ctx = sky.getContext("2d");
  const status = document.getElementById("status");
  const en = document.documentElement.getAttribute("lang") === "en";
  let best = Number(sky.getAttribute("data-best"));
  let state = "ready", key = false, pointer = false, frame = 0, last = 0;
  let y, velocity, distance, bonus, gates;

  function reset() {
    y = 180;
    velocity = distance = bonus = 0;
    gates = [{x: 362, y: 165, storm: 274}, {x: 666, y: 207, storm: 90}];
  }

  function score() {
    return Math.floor(distance / 10) + bonus;
  }

  function disk(x, y, r, color) {
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    ctx.fill();
  }

  function triangle(color, x, y, a, b, c, d) {
    ctx.fillStyle = color;
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(a, b);
    ctx.lineTo(c, d);
    ctx.closePath();
    ctx.fill();
  }

  function cloud(x, y, color) {
    disk(x - 21, y + 5, 15, color);
    disk(x - 2, y - 3, 22, color);
    disk(x + 20, y + 4, 16, color);
    ctx.fillRect(x - 21, y + 4, 41, 16);
  }


  function draw() {
    ctx.clearRect(0, 0, 720, 360);
    disk(576, 86, 44, "#ffeabd");
    disk(576, 86, 37, "#fff7de");
    for (let i = 0; i < 3; i++) {
      cloud(820 - (distance * 0.12 + i * 300 + 60) % 900, 74 + i * 21, "#c6edfa");
    }
    for (let i = 0; i < 5; i++) {
      const x = i * 205 - distance * 0.18 % 205;
      triangle("#71b7c9", x - 135, 360, x, 247, x + 135, 360);
      triangle("#e5f8fc", x - 34, 276, x, 247, x + 40, 281);
      triangle("#408eaa", x - 55, 360, x + 100, 293, x + 230, 360);
    }
    for (const gate of gates) {
      const x = gate.x;
      if (!gate.taken) {
        ctx.lineWidth = 6;
        ctx.strokeStyle = "#ffb32e";
        ctx.beginPath();
        ctx.arc(x, gate.y, 20, 0, Math.PI * 2);
        ctx.stroke();
        ctx.strokeStyle = "#fff6ad";
        ctx.lineWidth = 2;
        ctx.stroke();
      }
      const s = gate.storm;
      cloud(x, s, "#34476f");
      triangle("#ffdf60", x, s - 8, x - 10, s + 7, x + 6, s + 7);
      triangle("#ffdf60", x, s + 19, x + 10, s + 3, x - 6, s + 3);
    }

    const tilt = velocity * 0.055;
    ctx.fillStyle = "#e0faff";
    ctx.fillRect(47, y - 3, 30, 2);
    ctx.fillRect(66, y + 5, 21, 2);
    triangle("#244974", 90, y - 14, 144, y + tilt, 103, y + 16);
    triangle("#ffffff", 86, y - 17, 144, y + tilt, 105, y);
    triangle("#cdeaff", 105, y + 4, 144, y + tilt, 121, y + 16);
    ctx.fillStyle = "#ffffff";
    ctx.font = "bold 18px sans-serif";
    ctx.fillText("SCORE  " + score(), 20, 32);
    ctx.fillText("BEST  " + best, 550, 32);
  }

  function stop(next) {
    state = next;
    key = pointer = false;
    cancelAnimationFrame(frame);
    if (next === "over") {
      if (score() > best) {
        best = score();
        sky.setAttribute("data-record", String(best));
      }
      status.textContent = (en ? "Flight ended · " : "飛行終了　") + score() +
        (en ? " pts · Press Space or tap to retry" : " 点　スペースキーかタップで再挑戦");
    } else {
      status.textContent = en ? "Paused · Press Space or tap to resume" : "一時停止中　スペースキーかタップで再開";
    }
    draw();
  }

  function tick(now) {
    const dt = last ? Math.min((now - last) / 1000, 0.06) : 0;
    last = now;
    velocity = Math.max(-200, Math.min(200, velocity + (key || pointer ? -570 : 500) * dt));
    y += velocity * dt;
    const step = Math.min(275, 145 + distance / 100) * dt;
    distance += step;
    if (y < 16 || y > 344) return stop("over");
    for (const gate of gates) {
      gate.x -= step;
      const dx = Math.abs(gate.x - 114);
      if (dx < 52 && Math.abs(gate.storm - y) < 31) return stop("over");
      if (!gate.taken && dx < 18 && Math.abs(gate.y - y) <= 22) {
        bonus += 50;
        gate.taken = true;
      }
    }
    if (gates[0].x < -40) {
      gates.shift();
      const center = 100 + Math.random() * 160;
      gates.push({x: gates[0].x + 304, y: center, storm: center < 180 ? center + 97 : center - 97});
    }
    draw();
    frame = requestAnimationFrame(tick);
  }

  function start() {
    if (state === "running") return;
    if (state !== "paused") reset();
    state = "running";
    last = 0;
    status.textContent = en ? "In flight" : "飛行中";
    frame = requestAnimationFrame(tick);
  }

  function pause() {
    if (state === "running") stop("paused");
  }
  window.addEventListener("blur", pause);
  window.addEventListener("keydown", event => {
    if (event.key === " " || event.code === "Space") {
      event.preventDefault();
      if (!event.repeat) {
        key = true;
        start();
      }
    } else if (event.key === "p" || event.key === "P") pause();
  });
  window.addEventListener("keyup", event => {
    if (event.key === " " || event.code === "Space") key = false;
  });
  sky.addEventListener("pointerdown", () => { pointer = true; start(); });
  window.addEventListener("pointerup", () => { pointer = false; });
  sky.addEventListener("pointerleave", () => { pointer = false; });
  reset();
  draw();
  status.textContent = en ? "Press Space or tap the sky to fly" : "スペースキーか空をタップしてスタート";
})();
