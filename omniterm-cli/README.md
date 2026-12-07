# omniTerm CLI

A command launcher and external-agent interface for omniTerm. `session` controls terminals already open in the **native desktop app**, `files` operates its SFTP pages, and `ros` reads ROS 2 diagnostics on local/shared SSH hosts. Launcher commands open Codex Agent, local shells, SSH, forwarding, SFTP, and serial consoles in your existing terminal.

## 操作窗口里已经连接的资产（PR21 原生版）

需要包含外部接入通道的新原生构建。此前安装的 PR21 二进制没有此功能，需更新并重新打开窗口；Electron 版暂不提供这个入口。CLI 不重新登录资产，也不读取已保存的 SSH 密码或网页会话票据。

```sh
# 先启动新版桌面，连接资产；再在外部智能体所在终端执行：
node omniterm-cli/bin/omniterm.js session instances
node omniterm-cli/bin/omniterm.js session list
```

安装本地 CLI 后可直接使用 `omniterm`（安装方式见下方）。分发包中的 CLI 位于 `omniterm-cli/`，macOS 位于 App 的 `Contents/Resources/omniterm-cli/`；也可使用 `node <目录>/bin/omniterm.js`。需要 Node.js 22+。`omniterm ssh` 会新建连接；复用窗口连接应使用 `omniterm session`。

清单返回标签、初始连接信息、焦点、交互状态及 `ref: {sessionId, epoch}`。多实例时必须明确 `--instance INSTANCE_ID`，并在后续调用中保持它。以下占位符替换成清单中的实际值：

```sh
omniterm session read SESSION_ID --epoch EPOCH --lines 200

# 仅在已确认空的 bash 4.4+ / zsh 主提示符上运行一次。
# 脚本启用当前 shell 的就绪标记与探测键，SSH 同时开启该会话自动提交。
omniterm session setup SESSION_ID --epoch EPOCH --shell bash
omniterm session list

# 等 interaction.state=ready 且 autoSubmit=true 后执行。
omniterm session exec SESSION_ID --epoch EPOCH \
  --request-id inspect-001 --command 'hostname; id; pwd'

# 文件传入复杂脚本，避免本机 shell 提前展开变量。
omniterm session exec SESSION_ID --epoch EPOCH \
  --request-id inspect-002 --command-file ./inspect.sh --wait-ms 0
omniterm session result inspect-002 --wait-ms 30000
omniterm session cancel inspect-002

# 增量读取：LAST_SEQ_END 来自上次 read。
omniterm session read SESSION_ID --epoch EPOCH --since LAST_SEQ_END --lines 500

# 显式的键盘输入。--enter 提交；无该参数只输入文本。
omniterm session write SESSION_ID --epoch EPOCH --text 'y' --enter
```

`exec` 复用现有操作队列、连接代次绑定、SSH 行编辑器握手和 shell 完成信号，不依赖“安静几秒”或提示符文本猜测完成。`setup` 需要 emacs 键位，只修改当前 shell，不写启动配置；不要在密码提示、运行中的程序、未提交输入或续行提示符下调用。其他 shell 可读取和发送显式输入，但不能获得相同的完成保证。操作本机控制通道相当于使用当前用户的键盘权限；外部 CLI 的明确 exec 调用会授权这一条命令，无需再点内置 Agent 的批准卡片。

返回 JSON 包括 `instance`、`requestId`、`operation` 与 `output`；`completed` 才能说明收到命令完成信号。命令输出是合并的 PTY 文本（含可能的回显/提示符），不是分别捕获的 stdout/stderr。默认返回最近 200 行；`read --lines` 最多 2000 行。检查 `omittedLines`、`missingBytes` 和 read 的 `truncated`，缓冲区有上限且沿用现有脱敏规则。

CLI 退出码：`0` 成功/读/发送成功，`1` 错误或被阻止/取消，`2` 尚未结束或结果未知，`3` 命令完成但远端退出码非零。`--wait-ms` 默认 30000，`0` 立即返回；它只控制 CLI 等待。`--timeout-ms` 默认 120000，范围 1000–900000，超时不保证停止远端进程。`cancel` 尝试中断原操作所属终端。

每条新命令使用唯一 request-id。断开或 `outcomeUnknown` 后先查询同一 ID；相同 exec 参数和 ID 返回原操作，参数不同则拒绝。不要因退出码 2 自动用新 ID 重跑。记录只在当前进程有效；已结束操作沿用底层约 200 条的保留上限，超过上限的旧结果会明确不可用，仍不会重发原命令。每实例外部 exec 最多 4096 个 ID，满后需结束任务并重启应用。`write` 不具备幂等保护，只报告 `sent`、`completionKnown:false`；读输出确认状态，不自动重发。

接入通道只监听 `127.0.0.1` 的随机端口，以私有发现文件的随机 token 认证。Linux 目录为 `${XDG_CONFIG_HOME:-~/.config}/omniTerm/automation`，macOS 为 `~/Library/Application Support/omniTerm/automation`，Windows 为 `%APPDATA%/omniTerm/automation`。Unix 目录/文件权限为 0700/0600。CLI 不展示 token，并忽略崩溃残留的失效实例；正常关闭删除发现文件。桌面和 CLI 应以同一操作系统用户运行。可同时指定 `OMNITERM_AUTOMATION_DIR` 覆盖目录；设置 `OMNITERM_DISABLE_AUTOMATION=1` 启动桌面可关闭入口。

### ROS 2 机器人诊断

需要包含 ROS 工作台的新原生构建及相同版本 CLI。复用 SSH 终端绑定，不向终端注入按键，也不依赖 shell 就绪集成。

```sh
omniterm ros hosts
omniterm session bind SESSION_ID --epoch EPOCH --out robot.json
omniterm ros inspect --target robot.json --setup /opt/ros/humble/setup.bash --domain 0
omniterm ros sample --target robot.json --topic /scan --seconds 3 --expected-hz 10 \
  --request-id scan-check-001 --wait-ms 0
omniterm ros result scan-check-001 --instance INSTANCE_ID --wait-ms 30000
# 明确诊断本机时：
omniterm ros inspect --local
```

setup 路径属于目标主机，在独立 bash 中 source。未指定时选择继承的 ROS_DISTRO 标准环境或唯一安装的 `/opt/ros` 环境；overlay、多发行版需明确选择。终端临时 export、cwd、容器命名空间不继承，此版不自动进入容器。主机需有 bash/base64/Python 3 和兼容的 rclpy，不自动安装。`--domain` 可覆盖探针 Domain，省略则继承。`--localhost-only` / `--network` 分别覆盖目标端 `ROS_LOCALHOST_ONLY=1/0`，不传则继承；它们与选本机的 `--local` 含义不同。页面可选择“继承发现范围 / 仅本机发现 / 网络发现”。

图谱包含节点、Topic、端点 QoS、观察窗口的诊断和 WARN/ERROR 日志；`sample` 按需观察一个 Topic 2–10 秒，给出接收 Hz、带宽、间隔抖动。`--expected-hz` 使用已知基线，不作为通用默认。结果有截断标志；接收频率不等于发布端丢包率，不测量端到端延迟，不按节点名推测 PID。退出码 0 为完成且可用，1 失败/环境或类型不可用，2 仍运行。每实例最多两个并发探针、64 个保留请求；同 ID 同参数复用保留结果，不同参数拒绝。当前 API 不发布消息、写参数或调用控制服务。

详细边界见 [ROS 工作台设计](../docs/omniterm/design/ros2-workbench.md) 和 [Skill 的 ROS 参考](skills/omniterm-control/references/ros2.md)。

### 给 Codex / Claude Code 的 skill

分发完整的 [omniterm-control](skills/omniterm-control/SKILL.md) 文件夹，包含 `SKILL.md`、`scripts/omniterm.mjs` 和 `references/`，以保留按需读取的终端/SFTP/ROS/恢复说明。可以将整个文件夹放到使用者选择的 skill 目录。入口脚本优先定位随包 CLI，单独复制 skill 时可查找实际安装启动器；无法定位或候选不唯一时设置 `OMNITERM_CLI_ENTRY` 为具体 `bin/omniterm.js`。`node <skill目录>/scripts/omniterm.mjs --locate` 仅定位程序，后续参数原样转交 CLI，保留 JSON 和退出码。运行 CLI 的智能体需与 omniTerm 在同一操作系统中；WSL、容器和远程开发机不能自动共享宿主机的发现文件与本机端口。

## 稳定绑定资产终端和 SFTP 页面

外部智能体可以把目标固定在本地 JSON 文件，避免每次复制 ID/连接代次。绑定文件不包含控制 token，也不覆盖已有文件；重连或进程重启后确认目标并创建新绑定。

```sh
omniterm session bind SESSION_ID --epoch EPOCH --instance INSTANCE_ID --out asset.json
omniterm session info --target asset.json
omniterm session wait --target asset.json --until ready --wait-ms 10000
omniterm session exec --target asset.json --request-id check-001 --command 'hostname; pwd'
omniterm session search --target asset.json --query error
omniterm session wait --target asset.json --until output --since LAST_SEQ_END
```

内置 Agent 引擎异常退出只撤销自己的任务，不会撤销其他外部智能体的操作。

SFTP 页面使用独立的 `files` 子命令，可操作网页授权的独立文件窗口及 SSH 附属面板：

```sh
omniterm files list
omniterm files bind FILE_SESSION_ID --generation GENERATION --instance INSTANCE_ID --out files.json
omniterm files info --target files.json
omniterm files ls --target files.json --path /home/user --limit 200
omniterm files stat --target files.json --path /home/user/report.txt
omniterm files upload --target files.json --local ./report.txt --remote /home/user/report.txt --request-id upload-001
omniterm files download --target files.json --remote /home/user/report.txt --local ./copy.txt --request-id download-001
omniterm files result upload-001 --target files.json --wait-ms 30000
omniterm files cancel upload-001 --target files.json
omniterm files transfers --target files.json
omniterm files cancel-transfer --target files.json --transfer-id TRANSFER_ID
omniterm files mkdir --target files.json --path /home/user/new-folder
omniterm files rename --target files.json --path /home/user/a.txt --to /home/user/b.txt
omniterm files remove --target files.json --path /home/user/b.txt
omniterm files remove --target files.json --path /home/user/empty-folder --directory
```

远端路径必须绝对，传输目标是包含名字的精确路径；本地路径由 CLI 转成绝对路径，必须在应用所在文件系统可访问。默认拒绝覆盖；确需替换才传 `--overwrite`。目录传输需 `--recursive`，删除只支持单文件或空目录。`ls` 同步实际页面，传输进入同一队列，变更后刷新目录。CLI 列表通过 `--offset/--limit` 分页；检查 `nextOffset` 和 `truncated`。

文件操作通过 request-id 去重，修改动作或完整参数会拒绝；`files result` 查询状态/进度，CLI 等待超时不自动重发。连接更换/重连后 generation 变化，旧绑定不能发送新操作；原 request-id 仍可查询原结果。UI 清除已完成项不清除 CLI 结果。每实例最多 4096 个文件任务，仅在内存保存。元数据操作派发后不能安全取消；传输取消后仍应查询最终状态，递归任务不保证整体回滚。

更多边界和智能体操作流程见 [SFTP skill 参考](skills/omniterm-control/references/sftp.md)。桌面及 CLI 现在都遵循绝对的 `OMNITERM_DATA_DIR`（其 `automation/` 子目录），`OMNITERM_AUTOMATION_DIR` 优先级更高。

## Run from source

Requires Node.js 22 or later. This package has no npm runtime dependencies.

```sh
node omniterm-cli/bin/omniterm.js --help
node omniterm-cli/bin/omniterm.js doctor
```

Optionally install the local command from the repository root:

```sh
npm install -g ./omniterm-cli
omniterm --help
```

The package is private and has not been published to npm. A global install may require configuring npm's user prefix on your machine.

## Commands

```sh
# Codex Agent: arguments are passed through to Codex.
omniterm agent
omniterm agent exec "explain this repository"
omniterm agent --help

# Local shell. With no arguments, starts an interactive shell.
omniterm shell

# Native OpenSSH options, SSH config aliases, identities, and jump hosts work.
omniterm ssh -J bastion user@server
omniterm sftp user@server

# Local, remote, or SOCKS forwarding; Ctrl+C stops the foreground tunnel.
omniterm tunnel -L 8080:localhost:80 user@server
omniterm tunnel -R 9090:localhost:3000 user@server
omniterm tunnel -D 1080 user@server

# Python pyserial's miniterm: device and baud rate.
omniterm serial /dev/ttyUSB0 115200
# Windows:
omniterm serial COM3 115200
```

`tunnel` adds `ssh -N -o ExitOnForwardFailure=yes` and passes your remaining arguments to OpenSSH. Use OpenSSH's normal host-key verification and authentication. It does not store credentials or disable host-key checks. `sftp` opens the native interactive SFTP client; file-transfer commands are entered there. SSH and SFTP remain separate from the Agent's local session.

`serial` uses pyserial's miniterm keyboard controls; **Ctrl+]** exits by default. Use `omniterm serial --help` for miniterm options after installing its dependencies.

## Dependencies and platforms

| Capability              | Dependency                                                                         |
| ----------------------- | ---------------------------------------------------------------------------------- |
| Agent                   | Codex executable built from this repository or an existing Codex installation      |
| Shell                   | `$SHELL` or `/bin/sh` on macOS/Linux; PowerShell or `COMSPEC`/`cmd.exe` on Windows |
| SSH / forwarding / SFTP | OpenSSH client (`ssh`, `sftp`) on `PATH`                                           |
| Serial                  | Python 3 and `pyserial` installed in that interpreter's environment                |

On Windows, enable/install the OpenSSH Client feature if needed; native executable availability depends on the Windows installation. Unix shells, PowerShell, Python, and OpenSSH are external programs, not bundled with omniTerm.

Install pyserial in your chosen Python 3 environment, for example `python3 -m pip install pyserial` or `py -3 -m pip install pyserial` on Windows. If your Python installation requires a virtual environment, activate one first. The launcher never installs dependencies automatically.

On Windows, serial connections prefer `VIRTUAL_ENV\Scripts\python.exe`, then `python` or `python3` on `PATH`, and finally `py -3`. On macOS/Linux, they use `python3` or `python` on `PATH`. Install pyserial using the interpreter selected by `doctor` so the launcher can find it.

`doctor` checks dependencies locally and exits with status `1` if any capability is unavailable. A missing optional dependency only prevents that capability from working. It does not test remote hosts, authentication, serial hardware, or a model connection.

### Selecting the Agent

The launcher searches in this order:

1. `OMNITERM_CODEX_BIN`, when set (a single executable path or Codex's `.js` entrypoint).
2. This checkout's source-built package at `dist/omniterm-agent/bin/codex` (`codex.exe` on Windows).
3. This checkout's raw `codex-rs/target/debug/codex` then `codex-rs/target/release/codex` (`.exe` on Windows).
4. `codex` on `PATH` (including the standard global npm JS entrypoint on Windows).

After building and packaging the Rust Agent into `dist/omniterm-agent`, the launcher discovers it without any Codex installation on `PATH`. Keep that package directory intact, including its auxiliary executables and bundled tools. `scripts/build_codex_package.py` assembles the package from source-built artifacts; the Node launcher itself does not compile or download the Rust engine. Run `omniterm doctor` to check which executable was selected, then `omniterm agent --version` to verify that executable starts. This lookup support does not by itself establish that a Rust build or an authenticated Agent session has passed.

For custom Cargo target directories or a separately installed launcher, set `OMNITERM_CODEX_BIN` explicitly. It is a path, not a command string containing arguments. Windows `.cmd`/`.bat` overrides are rejected; point to the native executable or `@openai/codex/bin/codex.js` instead. Agent authentication, model configuration, approvals, and sandbox behavior remain those of the selected Codex installation, including its existing Codex home/configuration.

```sh
OMNITERM_CODEX_BIN=/path/to/codex omniterm agent
```

```powershell
$env:OMNITERM_CODEX_BIN = 'C:\path\to\codex.exe'
omniterm agent
```

## Development

```sh
node --test omniterm-cli/test/*.test.js
```

Tests cover argument boundaries, executable selection, Windows command handling, dependency failures, exit codes, and signal forwarding. On Windows, Ctrl+C is delivered by the shared console, allowing the child shell or Agent to handle it; the launcher does not force-kill it on that event. Hosted CI does not provide full interactive-console coverage. Real Ctrl+C behavior, SSH/SFTP hosts, serial devices, and Agent authentication need interactive testing on each target platform before a product release.

Licensed under Apache-2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).
