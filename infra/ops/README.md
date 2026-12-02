# Host operations

Housekeeping that keeps a factory host healthy. Everything here is part of
the repository on purpose: if a job matters to operating the factory, a
fresh clone must receive it, and it must state how to run on each host
class rather than assuming one operator's laptop.

## disk-sweep.sh

Daily disk hygiene: prunes Docker debris (stopped containers, dangling
images, build cache older than 48h, anonymous volumes) and deletes stale
per-lane cargo build caches under `MAMBO_SHARED_TARGET_ROOT`.

Why both: the control plane's images rebuild often enough that Docker
debris accumulates at gigabytes per day, and host-side build lanes
materialize multi-gigabyte cargo caches that outlive their lanes. The
sweep is the safety net; the primary rule is lifecycle ownership (whoever
creates a cache deletes it when its lane merges or is abandoned).

Digest-pinned images are protected from `docker image prune` only by a
tag; keep the pinned plane-a sandbox image tagged (see
`infra/plane-a/README` and the `pinned-local-keep` convention).

### Scheduling per host class

macOS (launchd): install a LaunchAgent that runs the script daily. A
minimal plist calling
`/bin/sh <repo>/infra/ops/disk-sweep.sh` with
`MAMBO_SHARED_TARGET_ROOT` set, scheduled via `StartCalendarInterval`,
loaded with `launchctl load`. The plist is host configuration, not
repository content; this script is the single source of the behavior.

Linux (cron or systemd timer):
`0 9 * * * MAMBO_SHARED_TARGET_ROOT=$HOME/work/sf-shared-target /bin/sh <repo>/infra/ops/disk-sweep.sh >> /tmp/mambo-disk-sweep.log 2>&1`

Windows: schedule the same script through Task Scheduler running under
Git Bash or WSL (`sh.exe <repo>\infra\ops\disk-sweep.sh`).

Cloud / containerized deployments: do not schedule this on the control
plane containers. Docker pruning is the engine host's concern (most
managed runtimes handle it), and the cargo sweep only applies to hosts
that run build lanes.
