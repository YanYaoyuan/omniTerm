// Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
import { randomUUID } from "node:crypto";
import { requestBridge } from "./bridge.js";
import { parseOptions, integer, loadTarget, chooseInstance, poll } from "./targets.js";

export const rosHelp = `Read ROS 2 diagnostics through native omniTerm (no terminal keystrokes).

Usage:
  omniterm ros hosts [--instance ID]
  omniterm ros inspect --local [--setup /opt/ros/humble/setup.bash] [--domain N]
  omniterm ros inspect --target terminal.json [--setup /workspace/install/setup.bash]
  omniterm ros sample --target terminal.json --topic /scan [--seconds 3] [--expected-hz 10]
  omniterm ros result REQUEST_ID [--wait-ms 30000] [--instance ID]

inspect/sample require --local OR an existing SSH terminal binding from session bind.
Explicit ID --epoch N is also accepted. Local shell bindings are not SSH targets.
All accept --instance. inspect/sample accept --request-id and --wait-ms (0 returns
immediately). Poll result after a timeout. Exit 0 ready, 1 failed/unavailable, 2 running.
Observation is bounded: 2–10s per selected topic; graph discovery takes ~1.5s.
Setup paths refer to the selected HOST; its setup.bash executes in a separate bash.
Without --setup, reuse ROS_DISTRO's /opt setup or the only installed /opt/ros setup.
Use --localhost-only for ROS_LOCALHOST_ONLY=1, --network for 0; omit to inherit.
This affects discovery on the target host, independently of local/SSH selection.
Multiple distributions/overlays require an explicit setup; active terminal exports,
container environments and working directory are not inherited from terminal input.
No package installation, publishing, parameter changes or control-service calls.
Receive frequency/bytes describe this observer, not publisher loss or end-to-end latency.
`;

export async function runRos(args, { env = process.env, platform = process.platform, output = s => process.stdout.write(s), errorOutput = s => process.stderr.write(s) } = {}) {
  let selected, requestId;
  try {
    if (!args.length || args[0] === "-h") { output(rosHelp); return 0; }
    const { positional, options } = parseOptions(args, ["instance", "target", "epoch", "setup", "domain", "topic", "seconds", "expected-hz", "request-id", "wait-ms"], ["local", "localhost-only", "network"]);
    if (options.help) { output(rosHelp); return 0; }
    const [action, id, ...extra] = positional;
    if (!["hosts", "inspect", "sample", "result"].includes(action)) throw new Error(`Unknown ros action: ${action}`);
    const probing = ["inspect", "sample"].includes(action);
    const allowed = probing ? ["instance", "target", "local", "epoch", "setup", "domain", "localhost-only", "network", "request-id", "wait-ms", ...(action === "sample" ? ["topic", "seconds", "expected-hz"] : [])] : action === "result" ? ["instance", "wait-ms"] : ["instance"];
    for (const key of Object.keys(options)) if (!allowed.includes(key)) throw new Error(`--${key} is not valid for ros ${action}`);
    if (extra.length || action === "hosts" && id !== undefined || action === "result" && !id) throw new Error("Invalid ROS arguments; see ros --help");
    const target = await loadTarget(options.target, "terminal");
    const params = {};
    if (probing) {
      if (options.local) {
        if (target || id || options.epoch !== undefined) throw new Error("Choose --local OR a bound SSH target");
        params.local = true;
      } else {
        if (target && (id || options.epoch !== undefined)) throw new Error("Use --target alone without ID/epoch");
        params.terminal = target?.terminal || id;
        params.epoch = target?.epoch ?? integer(options, "epoch");
        if (!params.terminal || params.epoch === undefined) throw new Error("Choose --local or an SSH --target (or ID --epoch N)");
      }
      const seconds = integer(options, "seconds", 3, 10);
      if (seconds < 2) throw new Error("--seconds must be 2–10");
      const config = { seconds };
      if (options["localhost-only"] && options.network) throw new Error("Choose --localhost-only OR --network, not both");
      if (options["localhost-only"]) config.localOnly = true;
      if (options.network) config.localOnly = false;
      if (options.setup !== undefined) {
        if (!options.setup.startsWith("/") || options.setup.includes("\0")) throw new Error("--setup must be an absolute POSIX path on the selected host");
        config.setup = options.setup;
      }
      if (options.domain !== undefined) config.domain = integer(options, "domain", undefined, 232);
      if (action === "sample") {
        if (!/^\/(?:[A-Za-z_][A-Za-z_0-9]*)(?:\/[A-Za-z_][A-Za-z_0-9]*)*$/.test(options.topic || "")) throw new Error("sample requires an absolute --topic /name");
        config.topic = options.topic;
        if (options["expected-hz"] !== undefined) {
          config.expectedHz = Number(options["expected-hz"]);
          if (!Number.isFinite(config.expectedHz) || config.expectedHz <= 0 || config.expectedHz > 100000) throw new Error("--expected-hz must be >0 and <=100000");
        }
      }
      requestId = options["request-id"] || randomUUID();
      Object.assign(params, { config, requestId });
    } else if (action === "result") { requestId = id; params.requestId = id; }
    const waitMs = integer(options, "wait-ms", 30000, 900000);
    selected = await chooseInstance(options, target, env, platform);
    let result = await requestBridge(selected, "ros." + action, params);
    if (probing || action === "result") result = await poll(result, r => r.operation?.status === "running", () => requestBridge(selected, "ros.result", { requestId }), waitMs);
    output(JSON.stringify({ instance: selected.instance, ...result }) + "\n");
    if (result.operation?.status === "running") return 2;
    return result.operation?.status === "failed" || result.snapshot?.status === "unavailable" || result.snapshot?.sample?.status === "unavailable" ? 1 : 0;
  } catch (error) {
    errorOutput(JSON.stringify({ error: error.message, ...(selected ? { instance: selected.instance } : {}), ...(requestId ? { requestId, note: "Query ros result with this ID before starting another observation." } : {}) }) + "\n");
    return 1;
  }
}
