# Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
"""Bounded observation node, executed in the selected host's ROS environment.

No publishing, parameter writes or control-service calls. Graph endpoints are
observations, not proof of delivery. Process identity is deliberately unknown.
"""
import base64
import glob
import json
import math
import os
import statistics
import sys
import time
import uuid

PREFIX = "@@omniterm_ros:"


def emit(result):
    encoded = json.dumps(result, ensure_ascii=True, allow_nan=False)
    if len(encoded) > 1800000:
        for topic in result.get("topics", []):
            topic["publishers"] = []
            topic["subscribers"] = []
        result["truncated"] = True
        result["notes"].append("响应过大，已省略端点详情。")
        encoded = json.dumps(result, ensure_ascii=True, allow_nan=False)
    print(PREFIX + encoded, flush=True)


def clean(value, limit=512):
    return "".join(c for c in str(value) if ord(c) >= 32)[:limit]


def endpoint(info):
    qos = info.qos_profile
    return {
        "node": (info.node_namespace.rstrip("/") + "/" + info.node_name),
        "reliability": clean(qos.reliability.name),
        "durability": clean(qos.durability.name),
        "history": clean(qos.history.name),
        "depth": qos.depth,
    }


def run(config):
    started = time.monotonic()
    result = {
        "schemaVersion": 1, "status": "unavailable", "capturedAt": time.time(),
        "environment": {
            "distro": clean(os.getenv("ROS_DISTRO", "")),
            "domainId": clean(os.getenv("ROS_DOMAIN_ID", "0")),
            "rmw": clean(os.getenv("RMW_IMPLEMENTATION", "default")),
            "setup": clean(os.getenv("OMNITERM_ROS_SETUP", "")),
            "availableSetups": sorted(glob.glob("/opt/ros/*/setup.bash"))[:32],
            "localOnly": clean(os.getenv("ROS_LOCALHOST_ONLY", "")),
            "discoveryRange": clean(os.getenv("ROS_AUTOMATIC_DISCOVERY_RANGE", "")),
        },
        "nodes": [], "topics": [], "diagnostics": [], "logs": [],
        "findings": [], "truncated": False,
        "limits": {"nodes": 256, "topics": 512, "endpointsPerTopic": 64,
                   "totalEndpoints": 4096, "qosPairsPerTopic": 64, "diagnostics": 64, "logs": 20},
        "notes": ["接收频率是本观察节点的测量值，不能据此计算发布端丢包率。",
                  "ROS 节点可能共用进程；未获得可靠关联时 PID 保持未知。"],
    }
    try:
        import rclpy
        from rclpy.qos import QoSProfile, ReliabilityPolicy, DurabilityPolicy
        from rclpy.qos import qos_check_compatible, QoSCompatibility
        from rosidl_runtime_py.utilities import get_message
    except (ImportError, OSError) as error:
        result["error"] = "ROS 2 Python 环境不可用：" + clean(error)
        result["findings"].append({"kind": "environment", "title": "选择 ROS 2 环境",
            "evidence": "未能加载 rclpy 或其动态库。", "advice": "选择机器人上的 setup.bash；容器内 ROS 需在该容器环境运行。"})
        return result
    node = None
    initialized = False
    try:
        # args=[] avoids interpreting omniTerm arguments as ROS remappings.
        rclpy.init(args=[])
        initialized = True
        node = rclpy.create_node("omniterm_observer_" + uuid.uuid4().hex[:10],
                                 enable_rosout=False, start_parameter_services=False)
        try:
            from rclpy.utilities import get_rmw_implementation_identifier
            result["environment"]["rmw"] = get_rmw_implementation_identifier()
        except ImportError:
            pass
        qos = QoSProfile(depth=10, reliability=ReliabilityPolicy.BEST_EFFORT,
                         durability=DurabilityPolicy.VOLATILE)
        diagnostics = {}
        subscriptions = []

        def on_diagnostic(message):
            if len(message.status) > 64:
                result["truncated"] = True
            for status in message.status[:64]:
                if len(status.values) > 12:
                    result["truncated"] = True
                key = (clean(status.name), clean(status.hardware_id))
                if key not in diagnostics and len(diagnostics) >= 64:
                    result["truncated"] = True
                    continue
                diagnostics[key] = {"name": key[0], "hardwareId": key[1],
                    "level": int.from_bytes(status.level, "little") if isinstance(status.level, bytes) else int(status.level), "message": clean(status.message),
                    "receivedAt": time.time(),
                    "values": [{"key": clean(v.key, 80), "value": clean(v.value, 160)}
                               for v in status.values[:12]]}

        def on_log(message):
            if message.level >= 30:
                result["logs"].append({"level": int(message.level), "node": clean(message.name),
                                       "message": clean(message.msg)})
                if len(result["logs"]) > 20:
                    result["truncated"] = True
                del result["logs"][:-20]

        try:
            from diagnostic_msgs.msg import DiagnosticArray
            for name in ["/diagnostics", "/diagnostics_agg"]:
                subscriptions.append(node.create_subscription(DiagnosticArray, name, on_diagnostic, qos))
        except ImportError:
            result["notes"].append("diagnostic_msgs 未安装；诊断消息不可用。")
        try:
            from rcl_interfaces.msg import Log
            subscriptions.append(node.create_subscription(Log, "/rosout", on_log, qos))
        except ImportError:
            result["notes"].append("rcl_interfaces 未安装；ROS 日志不可用。")
        # Let discovery settle, without using the ros2 daemon or spawning one CLI per topic.
        deadline = time.monotonic() + 1.5
        while time.monotonic() < deadline:
            rclpy.spin_once(node, timeout_sec=min(.1, deadline - time.monotonic()))
        names = node.get_node_names_and_namespaces()
        names = [(n, ns) for n, ns in names if n != node.get_name()]
        services = {name for name, _ in node.get_service_names_and_types()}
        for name, namespace in sorted(names)[:256]:
            full = namespace.rstrip("/") + "/" + name
            result["nodes"].append({"name": clean(full), "pid": None,
                                    "lifecycleAvailable": full + "/get_state" in services})
        if len(names) > 256:
            result["truncated"] = True
        graph = sorted(node.get_topic_names_and_types())
        selected = config.get("topic")
        # Always retain the explicitly selected topic even on a large graph.
        if selected:
            graph.sort(key=lambda row: (row[0] != selected, row[0]))
        budget = 4096
        selected_types = None
        for name, types in graph[:512]:
            publishers = [e for e in node.get_publishers_info_by_topic(name)
                          if e.node_name != node.get_name()]
            subscribers = [e for e in node.get_subscriptions_info_by_topic(name)
                           if e.node_name != node.get_name()]
            if not publishers and not subscribers and name != selected:
                continue
            pubs = publishers[:min(64, budget)]
            subs = subscribers[:min(64, max(0, budget - len(pubs)))]
            budget = max(0, budget - len(pubs) - len(subs))
            if len(types) > 4 or (len(pubs) > 8 and bool(subs)) or (len(subs) > 8 and bool(pubs)):
                result["truncated"] = True
            item = {"name": clean(name), "types": [clean(t) for t in types[:4]],
                    "publisherCount": len(publishers), "subscriberCount": len(subscribers),
                    "publishers": [endpoint(e) for e in pubs], "subscribers": [endpoint(e) for e in subs]}
            result["topics"].append(item)
            if len(pubs) != len(publishers) or len(subs) != len(subscribers):
                result["truncated"] = True
            if name == selected:
                selected_types = types
            if not publishers and subscribers and len(result["findings"]) < 64:
                result["findings"].append({"kind": "noPublisher", "topic": clean(name),
                    "title": "Topic 未发现发布者", "evidence": f"{name}：{len(subscribers)} 个订阅端，0 个发布端。",
                    "advice": "检查发布节点、Domain ID、发现范围和容器网络；发现快照可能尚未收敛。"})
            # Bound compatibility checks too; endpoint discovery alone isn't proof of delivery.
            mismatch = None
            for pub in pubs[:8]:
                for sub in subs[:8]:
                    compatibility, reason = qos_check_compatible(pub.qos_profile, sub.qos_profile)
                    if compatibility == QoSCompatibility.ERROR:
                        mismatch = clean(reason)
                        break
                if mismatch:
                    break
            if mismatch and len(result["findings"]) < 64:
                result["findings"].append({"kind": "qos", "topic": clean(name),
                    "title": "QoS 不兼容", "evidence": f"{name}：{mismatch}",
                    "advice": "比较发布端与订阅端的 reliability / durability 等 QoS。"})
        if len(graph) > 512:
            result["truncated"] = True
        result["diagnostics"] = list(diagnostics.values())
        if not result["nodes"]:
            result["findings"].append({"kind": "discovery", "title": "未发现其他 ROS 节点",
                "evidence": "发现窗口内未看到其他节点；这也可能是空环境。",
                "advice": "核对 setup、Domain ID、RMW、发现范围，以及 ROS 是否运行在另一个容器/网络命名空间。"})
        result["status"] = "ready"
        if selected:
            result["sample"] = {"topic": selected, "status": "unavailable", "messages": 0}
            if not selected_types or len(selected_types) != 1:
                result["sample"]["error"] = "Topic 未发现或具有多个类型；检查图谱与环境。"
            else:
                try:
                    message_type = get_message(selected_types[0])
                    arrivals, sizes = [], []

                    def receive(message):
                        now = time.monotonic()
                        # Bound retained measurements even for extremely high-rate topics.
                        if len(arrivals) >= 10000:
                            result["truncated"] = True
                            return
                        arrivals.append(now)
                        sizes.append(len(message))

                    subscriptions.append(node.create_subscription(message_type, selected, receive, qos, raw=True))
                    duration = config.get("seconds", 3)
                    before = time.monotonic()
                    started_at = time.time()
                    deadline = before + duration
                    while time.monotonic() < deadline and len(arrivals) < 10000:
                        rclpy.spin_once(node, timeout_sec=min(.1, deadline - time.monotonic()))
                    elapsed = time.monotonic() - before
                    gaps = [b - a for a, b in zip(arrivals, arrivals[1:])]
                    hz = (len(arrivals) - 1) / (arrivals[-1] - arrivals[0]) if gaps and arrivals[-1] > arrivals[0] else None
                    result["sample"] = {"topic": selected, "status": "completed", "messages": len(arrivals),
                        "windowSeconds": elapsed, "hz": hz, "bytesPerSecond": sum(sizes) / elapsed,
                        "maxGapMs": max(gaps) * 1000 if gaps else None,
                        "jitterMs": statistics.pstdev(gaps) * 1000 if gaps else None,
                        "headerAgeSeconds": None,
                        "clockNote": "按序列化消息接收时间计量；未解析 header 或测量端到端延迟。",
                        "observerQos": "BEST_EFFORT / VOLATILE", "measurementLimited": len(arrivals) >= 10000}
                    rate_series = []
                    for index in range(1, min(40, int(elapsed * 4)) + 1):
                        offset = index / 4.0
                        left = max(0.0, offset - 1.0)
                        window = [arrival for arrival in arrivals if left <= arrival - before <= offset]
                        rate = (len(window) - 1) / (window[-1] - window[0]) if len(window) >= 2 and window[-1] > window[0] else None
                        if len(arrivals) >= 10000 and offset > arrivals[-1] - before:
                            rate = None
                        rate_series.append({"offsetSeconds": offset, "hz": rate})
                    result["sample"]["startedAt"] = started_at
                    result["sample"]["rateSeries"] = rate_series
                    expected = config.get("expectedHz")
                    observed_rate = hz if hz is not None else len(arrivals) / elapsed
                    if not arrivals or (expected and observed_rate < expected * .8 and len(arrivals) < 10000):
                        rate_text = f"{hz:.1f} Hz" if hz is not None else "有效间隔不足"
                        expected_text = str(expected) if expected is not None else "未配置"
                        result["findings"].append({"kind": "rate", "topic": selected,
                            "title": "接收频率需要检查", "evidence": f"观察 {elapsed:.1f}s，收到 {len(arrivals)} 条；接收频率 {rate_text}，配置预期 {expected_text}。",
                            "advice": "区分发布端、网络、QoS 与观察端开销；零消息也可能是按需/瞬时话题。"})
                except (ImportError, AttributeError, RuntimeError, ValueError) as error:
                    result["sample"]["error"] = "无法订阅此类型：" + clean(error)
            result["diagnostics"] = list(diagnostics.values())
        for diagnostic in result["diagnostics"]:
            if diagnostic["level"] > 0 and len(result["findings"]) < 64:
                result["findings"].append({"kind": "diagnostic", "title": diagnostic["name"],
                    "evidence": diagnostic["message"], "advice": "检查对应硬件/驱动及其诊断键值；这是设备上报的状态。"})
        result["observationSeconds"] = time.monotonic() - started
        result["capturedAt"] = time.time()
        return result
    except Exception as error:
        result["status"] = "unavailable"
        result["error"] = clean(error)
        return result
    finally:
        if node is not None:
            node.destroy_node()
        if initialized:
            rclpy.shutdown()


if __name__ == "__main__":
    config = json.loads(base64.b64decode(sys.argv[1]))
    emit(run(config))
