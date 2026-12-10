"""Exercise an explicitly designated synthetic-test Windows codec, never a device.

python tools/test_windows_media_codec.py --wine wine /path/to/test-codec.exe
See docs/windows-media-capture.md. No compressed data from outside is used.
"""
import argparse
import os
import struct
import subprocess
import threading

RGB = 320 * 240 * 3
FRAME = bytes((64, 32, 32)) * 320 * 120 + bytes((210, 230, 190)) * 320 * 120


def record(ts, data):
    return struct.pack("<Iq", len(data), ts) + data


def records(data):
    while data:
        length, time = struct.unpack_from("<Iq", data)
        assert 0 < length <= 512 * 1024 and len(data) >= length + 12
        yield time, data[12:12 + length]
        data = data[12 + length:]


def run_test(command, production):
    def run(mode, data):
        return subprocess.run([*command, mode], input=data, capture_output=True, timeout=90)

    if production:
        result = run("decode", b"")
        assert result.returncode == 5 and not result.stdout, result
        print("Production codec refused to process frames outside the AppContainer job.")
        return

    encoded = run("encode", b"".join(record(i * 1250000, FRAME) for i in range(24)))
    assert encoded.returncode == 0 and encoded.stdout.startswith(b"KMC1"), encoded.stderr
    access_units = encoded.stdout[4:]
    assert len(list(records(access_units))) == 24
    decoded = run("decode", access_units)
    assert decoded.returncode == 0 and decoded.stdout.startswith(b"KMC1"), decoded.stderr
    frames = list(records(decoded.stdout[4:]))
    assert sorted(t for t, _ in frames) == [i * 1250000 for i in range(24)]
    for _, rgb in frames:
        assert len(rgb) == RGB
        assert all(abs(a-b) < 15 for a,b in zip(rgb[:3]+rgb[-3:], FRAME[:3]+FRAME[-3:]))
    for mode, body in [("decode", struct.pack("<I", 2**31)), ("encode", b"\x01"),
                       ("decode", record(0, b"abcdef"))]:
        result = run(mode, body)
        assert result.returncode == 2 and result.stdout == b"KMC1"
    print("24/24 frames verified for color and timestamps; malformed records rejected.")

    # A drained/offline result alone is not proof of a live media pipeline.
    enc_frames = list(records(access_units))
    for mode in ["encode", "decode"]:
        p = subprocess.Popen([*command, mode], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.DEVNULL)
        try:
            assert p.stdout.read(4) == b"KMC1"
            observed = threading.Event()
            def first_record():
                if p.stdout.read(12):
                    observed.set()
                while p.stdout.read(8192):
                    pass
            reader = threading.Thread(target=first_record, daemon=True)
            reader.start()
            first = None
            for i in range(24):
                packet = record(i*1250000, FRAME) if mode == "encode" else record(*enc_frames[i])
                p.stdin.write(packet); p.stdin.flush()
                if observed.wait(0.125):
                    first = i+1
                    break
            p.stdin.close()
            assert p.wait(timeout=15) == 0
            reader.join(timeout=3)
            print(f"First {mode} output before EOF after input frames:", first)
            assert first is not None, f"No live {mode} result"
        finally:
            if p.poll() is None:
                p.kill()
            p.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe")
    parser.add_argument("--wine", help="Wine launcher when not running natively")
    parser.add_argument("--production-refuses-unconfined", action="store_true")
    args = parser.parse_args()
    command = ([args.wine] if args.wine else []) + [os.path.abspath(args.exe)]
    run_test(command, args.production_refuses_unconfined)
