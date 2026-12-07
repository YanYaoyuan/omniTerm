#!/usr/bin/env python3
# Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
"""Real Humble nodes + native CLI/GUI in a private loopback Domain and Xvfb.

Requires sourced ROS installation, Xvfb, Openbox, XTest and Pillow. Owns only its
fixture processes; never uses real SSH assets or the current desktop.
"""
import argparse
import ctypes as C
import importlib.util
import json
import os
from pathlib import Path
import select
import shlex
import subprocess as S
import tempfile
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--xvfb", required=True)
    parser.add_argument("--wm", required=True)
    parser.add_argument("--wm-config", required=True)
    parser.add_argument("--setup", default="/opt/ros/humble/setup.bash")
    parser.add_argument("--domain", type=int, default=214, choices=range(1, 233))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    source = Path(__file__).resolve().parents[2]
    spec = importlib.util.spec_from_file_location("desktop", source / "omniterm-native/scripts/test-desktop-pet.py")
    desktop = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(desktop)
    spec = importlib.util.spec_from_file_location("external", source / "omniterm-native/scripts/test-external-cli.py")
    external = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(external)
    output = args.output
    output.mkdir(parents=True, exist_ok=True)
    processes = []
    d = None
    with tempfile.TemporaryDirectory(prefix="omniterm-ros-ui-") as temp, (output / "window.log").open("wb") as log:
        try:
            root = Path(temp)
            data = root / "data"
            data.mkdir()
            env = dict(os.environ, OMNITERM_DATA_DIR=str(data), OMNITERM_AUTOMATION_DIR=str(root / "automation"),
                       XDG_SESSION_TYPE="x11", WINIT_UNIX_BACKEND="x11", ROS_DOMAIN_ID=str(args.domain),
                       ROS_LOCALHOST_ONLY="1", RMW_IMPLEMENTATION="rmw_fastrtps_cpp")
            env.pop("WAYLAND_DISPLAY", None)
            (data / "native-settings.json").write_text(json.dumps({"theme": "codeDark", "restoreWorkspace": False,
                "sshConfigPrompt": False, "localShell": {"program": "/bin/bash", "args": ["--noprofile", "--norc", "-i"]}}))
            (data / "native-ui.json").write_text(json.dumps({"agentHidden": True}))
            read, write = os.pipe()
            processes.append(S.Popen([args.xvfb, "-displayfd", str(write), "-screen", "0", "1800x1300x24", "-nolisten", "tcp"], pass_fds=(write,), stdout=log, stderr=log))
            os.close(write)
            assert select.select([read], [], [], 10)[0]
            env["DISPLAY"] = ":" + os.read(read, 32).decode().strip()
            os.close(read)
            processes.append(S.Popen([args.wm, "--sm-disable", "--config-file", args.wm_config], env=env, stdout=log, stderr=log))
            fixture = source / "omniterm-native/scripts/ros-fixture.py"
            processes.append(S.Popen(["bash", "--noprofile", "--norc", "-c", f"source {shlex.quote(args.setup)}; exec /usr/bin/python3 {shlex.quote(str(fixture))} --domain {args.domain} --duration 300"], env=env, stdout=log, stderr=log))
            app = S.Popen([str(args.binary.resolve())], env=env, cwd=root, stdout=log, stderr=log)
            processes.append(app)
            d = desktop.Desktop(env)
            main = desktop.until(lambda: d.window("omniTerm"), "No app", 30)
            desktop.until(lambda: d.viewable(main), "App did not map")

            def cli(*arguments, code=0):
                result = S.run(["node", str(source / "omniterm-cli/bin/omniterm.js"), "ros", *arguments], env=env, capture_output=True, text=True, timeout=40)
                assert result.returncode == code, result.stdout + result.stderr
                return json.loads(result.stdout or result.stderr)

            cli("hosts")
            inspect = cli("inspect", "--local", "--setup", args.setup, "--domain", str(args.domain), "--request-id", "inspect-fixture")
            snapshot = inspect["snapshot"]
            assert any(n["name"] == "/omni_ros_fixture" and n["pid"] is None for n in snapshot["nodes"]), snapshot
            assert any(f["kind"] == "qos" for f in snapshot["findings"]), snapshot["findings"]
            assert any(f["kind"] == "noPublisher" and f["topic"] == "/omniterm_test/orphan" for f in snapshot["findings"])
            assert any(v["name"] == "omniterm_test/temperature" for v in snapshot["diagnostics"])
            repeated = cli("inspect", "--local", "--setup", args.setup, "--domain", str(args.domain), "--request-id", "inspect-fixture")
            assert repeated["snapshot"]["capturedAt"] == snapshot["capturedAt"], "Repeated ID reran probe"
            sample = cli("sample", "--local", "--setup", args.setup, "--domain", str(args.domain), "--topic", "/omniterm_test/scan", "--seconds", "3", "--expected-hz", "30")
            measured = sample["snapshot"]["sample"]
            assert 7 < measured["hz"] < 13, measured
            assert measured["messages"] >= 15 and measured["bytesPerSecond"] > 0, measured
            assert len(measured["rateSeries"]) >= 8, measured
            assert all(7 < point["hz"] < 13 for point in measured["rateSeries"] if point["hz"] is not None), measured
            assert any(f["kind"] == "rate" for f in sample["snapshot"]["findings"])
            missing = cli("sample", "--local", "--setup", args.setup, "--domain", str(args.domain), "--topic", "/omniterm_test/missing", code=1)
            assert missing["snapshot"]["sample"]["status"] == "unavailable"
            # A different payload may never reuse the retained observation ID.
            conflict = cli("inspect", "--local", "--setup", args.setup, "--domain", str(args.domain - 1), "--request-id", "inspect-fixture", code=1)
            assert "different" in conflict["error"]
            (output / "sample.json").write_text(json.dumps(sample, indent=2) + "\n")
            print("CLI real ROS checks passed", flush=True)
            d.focus(main)
            d.key("Control_L", 1)
            d.key("Shift_L", 1)
            d.tap("p")
            d.key("Shift_L", 0)
            d.key("Control_L", 0)
            time.sleep(.4)
            for c in "ros2":
                d.tap(c)
            d.tap("Return")
            monitor = desktop.until(lambda: d.window("omniTerm ROS 2"), "ROS window did not open", 20)
            desktop.until(lambda: d.viewable(monitor), "ROS window did not map")
            d.focus(monitor)
            d.x.XReconfigureWMWindow(d.d, monitor, 0, 15, C.byref(desktop.Changes(24, 24, 1150, 1000, 0, 0, 0)))
            d.flush()
            time.sleep(6)

            def capture(name):
                from PIL import ImageGrab
                x, y, w, h = d.geometry(monitor)
                ImageGrab.grab(xdisplay=env["DISPLAY"]).crop((x, y, x+w, y+h)).save(output / name)

            capture("overview-dark.png")
            print(json.dumps({"stage": "overview", "geometry": d.geometry(monitor)}), flush=True)
            d.key("Control_L", 1)
            d.tap("f")
            d.key("Control_L", 0)
            time.sleep(.3)
            for c in "scan":
                d.tap(c)
            d.tap("Return")
            time.sleep(.8)
            capture("selected-dark.png")
            # Coordinates stay inside the private test viewport.
            x, y, _, _ = d.geometry(monitor)
            d.click(x+220, y+648)
            time.sleep(8)
            d.move(x+1080, y+820)
            capture("topic-dark.png")
            d.click(x+575, y+30)
            time.sleep(.3)
            copied = json.loads(S.check_output(["xclip", "-selection", "clipboard", "-o"], env=env, text=True, timeout=5))
            assert copied["host"] == "local", copied
            assert copied["lastTopicSample"]["topic"] == "/omniterm_test/scan", copied
            assert 7 < copied["lastTopicSample"]["hz"] < 13, copied
            assert copied["lastTopicSample"]["capturedAt"] > 0
            d.click(x+95, y+514)
            time.sleep(.4)
            capture("nodes-dark.png")
            d.click(x+165, y+514)
            time.sleep(.4)
            capture("diagnostics-dark.png")
            d.click(x+42, y+514)
            time.sleep(.3)
            d.click(x+542, y+30)
            resource = desktop.until(lambda: d.window("omniTerm 系统诊断"), "Host resource drill-down failed", 10)
            external.close_window(env["DISPLAY"], resource)
            d.focus(main)
            mx, my, _, _ = d.geometry(main)
            d.click(mx+1208, my+18)
            time.sleep(.2)
            d.click(mx+1280, my+77)
            desktop.until(lambda: json.loads((data/"native-settings.json").read_text())["theme"] == "codeLight", "Light theme not persisted")
            d.focus(monitor)
            time.sleep(.8)
            capture("overview-light.png")
            d.x.XReconfigureWMWindow(d.d, monitor, 0, 15, C.byref(desktop.Changes(24, 24, 640, 420, 0, 0, 0)))
            d.flush()
            desktop.until(lambda: d.geometry(monitor)[2:] == (640, 420), "Minimum size failed")
            x, y, _, _ = d.geometry(monitor)
            for _ in range(20):
                d.click(x+600, y+180, button=4)
            time.sleep(.4)
            capture("compact.png")
            external.close_window(env["DISPLAY"], monitor)
            external.close_window(env["DISPLAY"], main)
            assert app.wait(timeout=10) == 0
            report = {"passed": True, "checks": ["real-humble-graph", "qos-incompatibility", "orphan-topic", "hardware-diagnostics", "idempotent-request", "receive-hz-and-bandwidth", "expected-hz-clue", "missing-topic", "request-conflict", "native-window", "ctrl-f-and-enter-selection", "native-topic-measurement", "copy-topic-snapshot", "node-and-hardware-tabs", "same-host-system-diagnostics", "light-dark", "minimum-size", "normal-close"]}
            (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
            print(json.dumps(report), flush=True)
        finally:
            if d:
                d.x.XCloseDisplay(d.d)
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=3)
                    except S.TimeoutExpired:
                        process.kill()
                        process.wait()


if __name__ == "__main__":
    main()
