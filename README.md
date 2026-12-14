# SigmaOS-process

`SigmaOS-process` provides a process descriptor table and lifecycle model for
SigmaOS tools. The library models PID allocation, parent/child relationships,
legal state transitions, nice values, CPU counters, and zombie reaping. The
`sigmaos-ps` CLI reads and updates a JSON-backed table.

This repository does not start host or kernel processes and does not implement
a CPU scheduler, thread model, or signal delivery. Integration with kernel
task creation and scheduling is still required before these descriptors can
represent live system processes.

State updates are written to a private temporary file in the destination
directory, synced, and atomically renamed over the JSON table. This prevents
partial files after an interrupted write; concurrent CLI updates still need
coordination and can overwrite one another.

## Build

```sh
cargo build
```

## See Also

- [SigmaOS-system](https://github.com/AaryanSinghChauhan09/SigmaOS-system) — system services and orchestration.
