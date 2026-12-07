# ROS 2 diagnostic workbench

Open **ROS 2 工作台** from the broadcast activity icon or the command palette. The first version supports local POSIX hosts and existing shared SSH sessions, with the same Code Modern dark/light themes and native egui/wgpu drawing as system diagnostics.

## Workflow

- Select the host, optional absolute setup.bash, Domain ID and discovery scope, then refresh. Changing the environment invalidates previous UI results and disables automatic refresh.
- See distribution, actual RMW, Domain, sourced setup, node/topic counts and received diagnostics.
- Search Topics with Ctrl+F; Enter selects the first matching name. Aligned columns show topic, publisher/subscriber counts and types. Selection shows a bounded publisher → topic → subscriber graph and expandable endpoint QoS.
- Measure one selected topic for 2–10 seconds: receive Hz, bytes/s, interval jitter, maximum interval and a rolling 1-second receive-rate curve within the observation window. An optional expected Hz provides a low-rate clue. Old measurements keep their capture time.
- Inspect node names and lifecycle-interface availability. Lifecycle state is not read, and PIDs remain unknown: multiple ROS component nodes may share one process. The CPU button opens system diagnostics for the same host without inventing a node/PID association.
- View `/diagnostics`, `/diagnostics_agg` and WARN/ERROR `/rosout` messages received during the observation. Evidence covers absent publishers, observed incompatible QoS, low receive rate, hardware warnings/errors and empty discovery; Topic clues select/filter the relevant topic.
- Copy a host-scoped JSON snapshot and the last selected-topic sample for further analysis.

![Dark workbench](ros2-overview-dark.png)

![Selected topic](ros2-topic-dark.png)

![Light workbench](ros2-overview-light.png)

## Collection and limits

Rust starts a bounded Python/rclpy observer through the existing shared SSH command channel, or locally. It does not type into the terminal, use the ros2 daemon, install packages, publish application messages, change parameters or invoke control services. Its temporary node/subscriptions are visible in discovery while running.

The target needs bash, base64, Python 3 and a compatible ROS 2/rclpy environment. Explicit setup paths execute in a separate non-login bash; path/config/helper text travel base64-encoded. Without an override, the runner sources the inherited ROS_DISTRO's standard `/opt/ros` setup, or the only installed distribution. Multiple distributions/overlays need selection. Discovery scope is independent of Domain and local/SSH selection: `--localhost-only` exports ROS_LOCALHOST_ONLY=1 after setup, `--network` exports 0, and omission inherits. The native selector has the same inherit/loopback/network choices and reports the observed value. Terminal-local exports, cwd and container namespaces are not inherited. This version does not enter Docker/Podman automatically. Local Windows probes are unsupported; select a shared Linux SSH host instead.

Discovery observes for ~1.5 seconds; selected-topic sampling adds its window. There is no persistent ROS worker while idle. Automatic graph refresh is opt-in every 10 seconds. Closing disables it; an already dispatched bounded observation finishes. Host/setup/Domain changes discard an old pending UI result. Up to two concurrent probes and 64 retained RPC results are allowed per application. A retained request ID with identical parameters reuses its result; conflicting parameters fail. Evicted IDs are unknown, not indefinitely idempotent.

Limits: 256 nodes, 512 topics, 64 endpoints per direction/topic, 4096 endpoints total, 8×8 QoS pair checks per topic, 64 diagnostic statuses with 12 key/value entries each, 20 warning/error logs, 10,000 arrivals (then the observation stops early), up to 40 intra-window rate points, 60 retained observation summaries and a transport read cap of 2 MiB (oversized/invalid responses fail without replacing valid UI data). The selected topic is prioritized in a large graph. Truncation is explicit. Raw subscriptions count serialized bytes without deserializing image/point-cloud payloads for display; message bodies do not cross SSH or enter model context.

Discovery endpoints do not prove delivery. Receive Hz/bandwidth describe this BEST_EFFORT / VOLATILE observer, not publisher loss. No end-to-end latency is calculated. On-demand/transient topics can legitimately produce zero received messages. Missing diagnostics are not a health certificate. QoS/evidence cover only the bounded observed graph. CPU is not assigned to a node without a proven process relationship.

The implementation uses [rclpy graph/subscription APIs](https://github.com/ros2/rclpy) and [standard diagnostics](https://github.com/ros/diagnostics). TF/3D/image rendering, control commands, lifecycle state queries, container entry and automatic PID correlation are outside this first version.

## CLI and Skill

```bash
omniterm ros hosts
omniterm session bind SESSION_ID --epoch EPOCH --out robot.json
omniterm ros inspect --target robot.json --setup /opt/ros/humble/setup.bash
omniterm ros sample --target robot.json --topic /scan --seconds 3 --expected-hz 10
```

Explicit local use: `omniterm ros inspect --local`. Every operation returns JSON. `--wait-ms 0` returns the request ID for `ros result`; use the same instance. Exit 0 means completed/available, 1 failed/unavailable environment or type, 2 still running. Snapshots use host Unix seconds.

The [omniterm-control Skill](../../../omniterm-cli/skills/omniterm-control/SKILL.md) routes ROS work to [its ROS reference](../../../omniterm-cli/skills/omniterm-control/references/ros2.md), preserving terminal bindings and loading ROS detail only when needed.

## Validation

`omniterm-native/scripts/test-ros-workbench.py` launches actual Humble publishers/subscribers on an explicit private loopback-only Domain and an isolated Xvfb/Openbox desktop. It verifies graph discovery, incompatible QoS, an orphan topic, hardware warnings, retained results, request conflicts, measured receive frequency/bandwidth and an unavailable topic. It never connects to real assets. The fixture also exercises native selection, measurement, copy, theme changes and minimum sizing. A real ARM64/Humble/Fast DDS host was also checked through the native shared SSH channel: loopback discovery, an existing ~30 Hz video topic and a bounded 0.5× MCAP replay (~15 Hz) on a separate loopback Domain. The private replay used rosbag2_py to publish one remapped video topic and its exit was verified. Windows/macOS GUI and other distributions/RMW implementations still require separate validation.

Rust regressions cover shell punctuation in setup paths, configuration/schema validation, bounded admission, rejected missing/mixed targets and narrow-window geometry. CLI tests check pinned bindings, single dispatch/polling, invalid arguments and unavailable/pending exit codes. The authenticated terminal-host extension admits the ROS namespace while rejecting arbitrary Host proxy calls.

Final Linux validation: 196 native tests passed (12 dedicated-service fixtures ignored), 119 terminal-host tests and 47 CLI tests passed. Release build, all-targets clippy with warnings denied, Skill validation and the real Humble/Xvfb interaction fixture passed. Existing Fcitx repair and its unit regressions remain on this branch.
