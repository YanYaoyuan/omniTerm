#!/usr/bin/env python3
# Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
"""Real Fcitx 4/XIM regression in a private D-Bus and Xvfb desktop.

Run under dbus-run-session. Never changes the real desktop's input method.
Requires Xvfb, Openbox, fcitx + googlepinyin, Node and X11/XTest/Pillow.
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


def module(name, filename):
    spec = importlib.util.spec_from_file_location(name, filename)
    result = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(result)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--xvfb', required=True)
    parser.add_argument('--wm', required=True)
    parser.add_argument('--wm-config', required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    assert os.environ.get('DBUS_SESSION_BUS_ADDRESS'), 'Run inside dbus-run-session'
    scripts = Path(__file__).resolve().parent
    desktop = module('desktop_fixture', scripts / 'test-desktop-pet.py')
    external = module('external_fixture', scripts / 'test-external-cli.py')
    cli = scripts.parents[1] / 'omniterm-cli/bin/omniterm.js'
    args.output.mkdir(parents=True, exist_ok=True)
    processes = []
    display = None
    with tempfile.TemporaryDirectory(prefix='omniterm-fcitx-') as temporary, (args.output / 'window.log').open('wb') as log:
        try:
            root = Path(temporary)
            env = dict(os.environ, HOME=str(root), XDG_CONFIG_HOME=str(root/'config'), XDG_CACHE_HOME=str(root/'cache'), OMNITERM_DATA_DIR=str(root/'data'), OMNITERM_AUTOMATION_DIR=str(root/'automation'), XMODIFIERS='@im=fcitx', GTK_IM_MODULE='fcitx', WINIT_UNIX_BACKEND='x11', XDG_SESSION_TYPE='x11')
            env.pop('WAYLAND_DISPLAY', None)
            env.pop('OMNITERM_DISABLE_AUTOMATION', None)
            config = root/'config/fcitx'
            config.mkdir(parents=True)
            (config/'profile').write_text('[Profile]\nCurrentIM=googlepinyin\nEnabledIMList=fcitx-keyboard-us:True,googlepinyin:True\n')
            (config/'config').write_text('[Hotkey]\nTriggerKey=CTRL_SPACE\nSwitchKey=L_SHIFT\n[Program]\nDelayStart=0\n')
            data = root/'data'
            data.mkdir(mode=0o700)
            (data/'native-settings.json').write_text(json.dumps({'restoreWorkspace': False, 'sshConfigPrompt': False, 'localShell': {'program': '/bin/bash', 'args': ['--noprofile', '--norc', '-i']}}))
            (data/'native-ui.json').write_text(json.dumps({'agentHidden': True}))
            read, write = os.pipe()
            processes.append(S.Popen([args.xvfb, '-displayfd', str(write), '-screen', '0', '1600x1100x24', '-nolisten', 'tcp'], pass_fds=(write,), stdout=log, stderr=log))
            os.close(write)
            assert select.select([read], [], [], 10)[0], 'Xvfb startup timeout'
            number = os.read(read, 32).decode().strip()
            os.close(read)
            assert number.isdigit()
            env['DISPLAY'] = ':' + number
            processes.append(S.Popen([args.wm, '--sm-disable', '--config-file', args.wm_config], env=env, stdout=log, stderr=log))
            processes.append(S.Popen(['fcitx', '-D', '-s', '0'], env=env, stdout=log, stderr=log))
            time.sleep(1)
            app = S.Popen([str(args.binary.resolve())], env=env, cwd=root, stdout=log, stderr=log)
            processes.append(app)
            display = d = desktop.Desktop(env)
            window = desktop.until(lambda: d.window('omniTerm'), 'Native window did not start', 30)
            desktop.until(lambda: d.viewable(window), 'Native window did not map', 30)
            d.focus(window)
            x, y, _, _ = d.geometry(window)
            d.click(x+450, y+300)
            time.sleep(.5)

            def call(*arguments, expected=0):
                result = S.run(['node', str(cli), 'session', *map(str, arguments)], env=env, capture_output=True, text=True, timeout=35)
                assert result.returncode == expected, result.stdout + result.stderr
                return json.loads(result.stdout)

            terminal = desktop.until(lambda: (call('list')['terminals'] or [None])[0], 'No terminal')
            target = [terminal['ref']['sessionId'], '--epoch', terminal['ref']['epoch']]
            call('setup', *target, '--shell', 'bash')
            desktop.until(lambda: call('list')['terminals'][0]['interaction']['state'] == 'ready', 'Shell integration not ready')
            # A raw reader proves exact PTY bytes without submitting typed shell commands.
            capture = root/'input.bin'
            ready = root/'reader.ready'
            code = "import os,sys,termios,tty;fd=0;old=termios.tcgetattr(fd);tty.setraw(fd);open(sys.argv[2],'wb').close();data=bytearray();\ntry:\n while True:\n  b=os.read(fd,1)\n  if b==b'\\x04':break\n  data.extend(b)\nfinally:\n termios.tcsetattr(fd,termios.TCSANOW,old)\nopen(sys.argv[1],'wb').write(data)"
            command = 'python3 -c ' + shlex.quote(code) + ' ' + shlex.quote(str(capture)) + ' ' + shlex.quote(str(ready))
            call('exec', *target, '--request-id', 'ime-raw-reader', '--command', command, '--wait-ms', 0, expected=2)
            desktop.until(ready.exists, 'Raw reader not ready')
            def state():
                return S.check_output(['fcitx-remote'], env=env, text=True, timeout=5).strip()
            states = {}
            for mode, flag, expected_state in [('english', '-c', '1'), ('chinese', '-o', '2')]:
                S.run(['fcitx-remote', flag], env=env, check=True)
                desktop.until(lambda: state() == expected_state, 'Fcitx did not switch to ' + mode)
                states[mode] = [state()]
                for _ in range(5):
                    d.tap('space')
                    time.sleep(.15)
                    states[mode].append(state())
                    assert state() == expected_state, (mode, states[mode])
            d.tap('n')
            d.tap('i')
            time.sleep(.2)
            d.tap('space')
            time.sleep(.3)
            assert state() == '2', 'Candidate confirmation reset the input method'
            d.tap('Return')
            time.sleep(.2)
            assert state() == '2', 'Enter reset the input method'
            d.key('Control_L', True)
            d.tap('space')
            d.key('Control_L', False)
            desktop.until(lambda: state() == '1', 'Ctrl+Space no longer toggles IME')
            d.tap('a')
            d.key('Control_L', True)
            d.tap('d')
            d.key('Control_L', False)
            desktop.until(capture.exists, 'Raw reader did not finish')
            assert capture.read_bytes() == b' '*10 + '你'.encode() + b'\ra', capture.read_bytes()
            # Real keyboard input deliberately takes over an externally tracked command.
            result = call('exec', *target, '--request-id', 'ime-raw-reader', '--command', command, expected=2)
            assert result['operation']['status'] == 'takenOver', result
            d.screenshot(args.output/'fcitx.png')
            external.close_window(env['DISPLAY'], window)
            assert app.wait(timeout=10) == 0
            report = {'passed': True, 'states': states, 'checks': ['plain-spaces-preserve-english', 'plain-spaces-preserve-chinese', 'candidate-space-commits-once', 'enter-keeps-chinese', 'ctrl-space-still-toggles', 'exact-pty-bytes', 'normal-close']}
            (args.output/'report.json').write_text(json.dumps(report, indent=2)+'\n')
            print(json.dumps(report))
        except BaseException:
            if display:
                display.screenshot(args.output/'failure.png')
            raise
        finally:
            if display:
                display.x.XCloseDisplay(display.d)
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=3)
                    except S.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=3)


if __name__ == '__main__':
    main()
