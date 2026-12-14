# SigmaOS process table

## Scope

`SigmaOS-process` stores process descriptors and models lifecycle transitions
for SigmaOS tools. It provides PID allocation, parent/child relationships,
nice values, CPU counters, runnable and zombie queries, and child reaping.
The `sigmaos-ps` command persists this model as JSON.

This component does not launch operating-system processes, schedule kernel
tasks, deliver signals, or provide thread management. Those capabilities
require integration with the SigmaOS kernel and are not implemented here.

## Lifecycle invariants

- PID 1 is always present and cannot exit.
- A process can spawn only while its parent is alive.
- Exiting a process reparents its children to PID 1 and removes the old
  parent's child links.
- Reaping transitions zombie children to dead and removes their PID from the
  reaper's child list.
- Time and CPU accounting saturate at the largest representable value.

## Integration status

The process table is currently a standalone model and JSON-backed CLI. A
kernel task backend, scheduler integration, signal delivery, access control,
and multi-process-safe persistence remain future work. CLI state replacement
is atomic and creates private temporary files, but simultaneous commands are
not serialized. The component manifest lists only the behavior implemented
by this repository.
