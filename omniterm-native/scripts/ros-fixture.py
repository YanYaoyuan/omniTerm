#!/usr/bin/env python3
# Copyright 2026 omniTerm contributors. SPDX-License-Identifier: Apache-2.0
"""Bounded ROS fixture on loopback and an explicitly selected private Domain.

Publishes only /omniterm_test/* and test diagnostics. Never connects to an asset.
Launch inside a sourced ROS environment; the caller owns and terminates this PID.
"""
import argparse
import json
import os
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--domain", type=int, required=True, choices=range(1, 233))
    parser.add_argument("--duration", type=int, default=180, choices=range(1, 601))
    args = parser.parse_args()
    os.environ["ROS_DOMAIN_ID"] = str(args.domain)
    os.environ["ROS_LOCALHOST_ONLY"] = "1"
    import rclpy
    from rclpy.qos import QoSProfile, ReliabilityPolicy
    from std_msgs.msg import String
    from diagnostic_msgs.msg import DiagnosticArray, DiagnosticStatus, KeyValue

    rclpy.init(args=[])
    node = rclpy.create_node("omni_ros_fixture")
    best = QoSProfile(depth=10, reliability=ReliabilityPolicy.BEST_EFFORT)
    reliable = QoSProfile(depth=10, reliability=ReliabilityPolicy.RELIABLE)
    publisher = node.create_publisher(String, "/omniterm_test/scan", best)
    node.create_subscription(String, "/omniterm_test/scan", lambda _: None, reliable)
    node.create_subscription(String, "/omniterm_test/orphan", lambda _: None, best)
    diagnostics = node.create_publisher(DiagnosticArray, "/diagnostics", 10)
    node.create_timer(.1, lambda: publisher.publish(String(data="omniterm-ros-test")))

    def diagnostic():
        message = DiagnosticArray()
        message.status = [DiagnosticStatus(level=bytes([1]), name="omniterm_test/temperature",
            message="Fixture temperature warning", hardware_id="test-only",
            values=[KeyValue(key="temperature", value="82 C")])]
        diagnostics.publish(message)

    node.create_timer(.4, diagnostic)
    node.create_timer(2.0, lambda: node.get_logger().warning("omniterm test warning"))
    deadline = time.monotonic() + args.duration
    print(json.dumps({"ready": True, "domain": args.domain, "pid": os.getpid()}), flush=True)
    try:
        while time.monotonic() < deadline:
            rclpy.spin_once(node, timeout_sec=.1)
    finally:
        node.destroy_node()
        rclpy.shutdown()


if __name__ == "__main__":
    main()
