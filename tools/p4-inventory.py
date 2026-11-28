#!/usr/bin/env python3
"""Scarlett CommandList / Queue / Device vtable vs victory-gpu wired slots."""
from __future__ import annotations

import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
XS = (ROOT / ".tmp-gdk-headers/d3d12_xs.h").read_text(encoding="utf-8", errors="replace")


def vtable_methods(struct: str) -> list[str]:
    m = re.search(rf"struct {struct}\s*\{{(.*?)\n\}};", XS, re.S)
    if not m:
        return []
    out = []
    for line in m.group(1).split("\n"):
        if "Function_Table" in line or "D3DAPI" not in line:
            continue
        name = re.search(r"\* (\w+)\)", line)
        if name:
            out.append(name.group(1))
    return out


def wired_slots(rs_path: Path) -> set[int]:
    text = rs_path.read_text(encoding="utf-8")
    slots = {int(x) for x in re.findall(r"\((\d+), \w+ as \*const \(\)\)", text)}
    slots |= {int(x) for x in re.findall(r"\((\d+), ignored_state", text)}
    slots |= {int(x) for x in re.findall(r"\((\d+), object::", text)}
    slots |= {int(x) for x in re.findall(r"^\s*f\[(\d+)\]", text, re.M)}
    return slots


def stub_names(rs_path: Path) -> set[str]:
    text = rs_path.read_text(encoding="utf-8")
    stubs = set(re.findall(r"fn (build_as_batched2|dispatch_rays_x|prefetch_\w+|ignored_state)", text))
    return stubs


CHILD = 8  # IUnknown + ID3D12Object + ID3D12DeviceChild

queue_q = vtable_methods("D3D12CommandQueue_Function_Table")
list_q = (
    vtable_methods("D3D12GraphicsCommandList_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList1_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList2_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList3_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList4_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList5_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList6_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList7_Function_Table")
    + vtable_methods("D3D12GraphicsCommandList8_Function_Table")
)
dev_q = (
    vtable_methods("D3D12Device_Function_Table")
    + vtable_methods("D3D12Device1_Function_Table")
    + vtable_methods("D3D12Device2_Function_Table")
    + vtable_methods("D3D12Device3_Function_Table")
    + vtable_methods("D3D12Device4_Function_Table")
    + vtable_methods("D3D12Device5_Function_Table")
    + vtable_methods("D3D12Device6_Function_Table")
    + vtable_methods("D3D12Device7_Function_Table")
    + vtable_methods("D3D12Device8_Function_Table")
    + vtable_methods("D3D12Device9_Function_Table")
    + vtable_methods("D3D12Device10_Function_Table")
    + vtable_methods("D3D12Device11_Function_Table")
)

queue_rs = wired_slots(ROOT / "crates/victory-gpu/src/queue.rs")
list_rs = wired_slots(ROOT / "crates/victory-gpu/src/list.rs")
dev_rs = wired_slots(ROOT / "crates/victory-gpu/src/device.rs")


def classify(names: list[str], wired: set[int], table: int) -> dict[str, str]:
    rows = {}
    for i, name in enumerate(names):
        slot = CHILD + i if table == "iface" else i
        if slot in wired:
            rows[name] = "wired"
        else:
            rows[name] = "missing"
    return rows


def count(rows: dict[str, str]) -> tuple[int, int, int]:
    w = sum(1 for v in rows.values() if v == "wired")
    m = len(rows) - w
    return w, m, len(rows)


queue_rows = {n: ("wired" if CHILD + i in queue_rs else "missing") for i, n in enumerate(queue_q)}
list_rows = {n: ("wired" if CHILD + i in list_rs else "missing") for i, n in enumerate(list_q)}
dev_rows = {n: ("wired" if CHILD + i in dev_rs else "missing") for i, n in enumerate(dev_q)}

# Stubs counted separately (wired but no-op / partial)
STUBS = {
    "BuildRaytracingAccelerationStructureBatched2X",
    "DispatchRaysX",
    "PrefetchMemoryX",
    "PrefetchPipelineStateX",
    "SignalX",
    "WaitX",
    "GetClockCalibration",
    "SuspendX",
    "ResumeX",
    "KickoffX",
    "ScheduleFrameEventX",
    "CreatePlacedResourceX1",
}

HOT = [
    "ExecuteCommandLists2X",
    "PresentX",
    "Signal2X",
    "SignalX",
    "WaitX",
    "BarrierGroups",
    "CopyMemoryToMemoryX",
    "CopyTextureRegionX",
    "CopyResourceX",
    "ResourceBarrierX",
    "SyncTopOfPipeX",
    "SyncBottomOfPipeX",
    "GetFrameStatisticsX",
    "SetFrameIntervalX",
    "ScheduleFrameEventX",
    "WaitForFrameEventX",
    "CreateGraphicsX",
    "CreateComputeX",
    "CreateCommittedResource3",
    "CreatePlacedResourceX1",
    "CopyPageMappingsBatchX",
    "SuspendX",
    "ResumeX",
    "DispatchMesh",
    "DispatchRaysX",
    "BuildRaytracingAccelerationStructureBatched2X",
    "DriverHintX",
    "ResetX",
    "EnableLiveDebuggingX",
]

print("# P4 Scarlett iface inventory (generated)")
print()
for label, rows, wired in [
    ("CommandQueue", queue_rows, queue_rs),
    ("CommandList", list_rows, list_rs),
    ("Device", dev_rows, dev_rs),
]:
    w, m, t = count(rows)
    print(f"## {label}: {t} methods | wired {w} | missing {m}")
    print()
    print("| Slot | Method | Status |")
    print("|------|--------|--------|")
    names = list(rows.keys())
    for i, name in enumerate(names):
        base = CHILD if label != "Device" else CHILD
        slot = base + i if label in ("CommandQueue", "CommandList") else CHILD + i
        if label == "Device":
            slot = CHILD + i
        st = rows[name]
        if name in STUBS and st == "wired":
            st = "stub"
        print(f"| 0x{slot * 8:x} ({slot}) | {name} | {st} |")
    print()

print("## Top hot APIs (missing or stub)")
print()
print("| API | Object | Status |")
print("|-----|--------|--------|")
all_maps = {
    **{f"queue::{k}": v for k, v in queue_rows.items()},
    **{f"list::{k}": v for k, v in list_rows.items()},
    **{f"device::{k}": v for k, v in dev_rows.items()},
}
for api in HOT:
    for prefix, rows in [("queue", queue_rows), ("list", list_rows), ("device", dev_rows)]:
        if api in rows:
            st = rows[api]
            if api in STUBS and st == "wired":
                st = "stub"
            print(f"| {api} | {prefix} | {st} |")
            break
    else:
        # fuzzy
        if api == "GetFrameStatisticsX":
            print(f"| {api} | device (frame::statistics) | wired |")
        elif api == "SetFrameIntervalX":
            print(f"| {api} | device (frame::set_interval) | wired |")
        elif api == "GetClockCalibration":
            print(f"| {api} | queue | stub |")
        elif api == "KickoffX":
            print(f"| {api} | queue (list DMA KickoffX still missing) | stub |")
        elif api == "SetHDRToneMapperX":
            print(f"| {api} | queue | missing (slot 33 = ExecuteCommandLists2X) |")
        elif api == "CreatePlacedResourceX1":
            print(f"| {api} | device11 slot 130 | stub |")
        elif api == "ScheduleFrameEventX":
            print(f"| {api} | device (frame::schedule) | stub |")
        elif api == "WaitForFrameEventX":
            print(f"| {api} | device (frame::wait) | wired |")
        elif api == "BarrierGroups":
            print(f"| BarrierGroups | list (barrier_groups) | wired |")
        else:
            print(f"| {api} | ? | unscanned |")