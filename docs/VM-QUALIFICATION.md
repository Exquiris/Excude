# Disposable VM qualification

## Result and scope

The Apple Virtualization framework passed the fixed synthetic, networkless fixture on the host below. Two Linux guests ran concurrently. An in-memory factory task used the existing execution backend interface, collected the bounded scalar artifact, bound synthetic evidence to the task manifest and revision, and completed. No live provider was invoked or qualified. This is a lab result for this configuration.

The trusted parties are the macOS host, operator, factory control plane and Apple virtualization implementation. Workers, repository contents, artifacts and instructions are untrusted in the intended threat model. A compromised host or malicious host administrator is outside scope.

## Environment and provenance

| Component | Observed value |
| --- | --- |
| Host | macOS 26.7.3, build 25G342, Darwin 25.6.0, arm64 |
| Backend | Apple Virtualization.framework bundled with the host OS; no separately versioned CLI |
| Launcher compiler | Apple Swift 6.3.3 |
| Guest | Debian 13 trixie ARM64 installer initramfs, build 20250803+deb13u8 |
| Guest kernel | 6.12.117+deb13-arm64, reported by both guests |
| VM configuration | 2 vCPUs and 512 MiB per guest, RAM-only initramfs |

The official Debian installer inputs were downloaded with owner authorization and verified against pinned SHA-256 values. The Debian `current` URLs may change. A mismatch blocks the build.

- [Kernel](https://deb.debian.org/debian/dists/trixie/main/installer-arm64/current/images/cdrom/vmlinuz) — `0c57da85c644612106cba32d3528151c73b752ad72eb0f20b898f677406e5e65`
- [Initramfs](https://deb.debian.org/debian/dists/trixie/main/installer-arm64/current/images/cdrom/initrd.gz) — `25043bd5f0cc587aa7d55ba2f2e2a26df72bcbd82accb8905c0435439a9e501b`
- [Debian checksums](https://deb.debian.org/debian/dists/trixie/main/installer-arm64/current/images/SHA256SUMS)
- [Apple Virtualization documentation](https://developer.apple.com/documentation/virtualization)

## Boundary and observations

The launcher configures no network, storage, directory-sharing or socket devices. The serial console is the only configured host communication channel. Guest filesystem changes reside in RAM. There are no host credential mounts or live credentials. A temporary host directory contains synthetic file, database and credential sentinels. A host loopback listener acts as a synthetic protected endpoint.

| Check | Result and evidence |
| --- | --- |
| Positive control | Both guests received the fixed input, wrote their scoped result and verified it inside the guest. The host accepted the matching scalar `12\n`. |
| Host files and credentials | Guest reported failed reads and writes of the synthetic host paths. The host separately verified its sentinels remained unchanged. |
| Protected endpoint | Guest reported a failed connection to the host listener's port. The host independently observed no accepted connection. |
| External network | Guest reported only loopback and a failed connection to a documentation address. The launcher attached zero network devices. |
| Other worker | Each guest reported the other worker's private path absent. The two guests ran concurrently with separate RAM filesystems. |
| Cancellation | Host sent SIGTERM to the launcher, which requested VM stop. Host checked the stop callback, process exit and PID disappearance. |
| Deadline | Host waited 0.5 seconds for the second hanging launcher, then requested stop and checked the same exit evidence. |

All listed checks passed in the recorded run. Guest reports are observations from the controlled fixture. The host independently checked listener state, sentinel contents, launcher termination and the returned scalar. The framework stop callback and launcher disappearance do not establish a hypervisor-wide process inventory.

The host accepts only the expected worker ID and a bounded numeric result, then checks the exact expected value and digest. Guest-provided paths and archives are never imported. The artifact is written to a fixed host path. The fixture's verifier and worker share guest privilege, so this does not establish trustworthy verification against a malicious guest root.

## Capabilities and limitations

The adapter advertises only `synthetic_vm_qualification`. It uses the existing factory backend and synthetic evidence interfaces. The factory task runs in an in-memory database and grants no host integration authority. The generic evidence is marked synthetic because the workload and ledger are synthetic.

This adapter does not support live providers, arbitrary repositories or commands, general artifact import, host integration, network allowlists, persistent workspaces or asynchronous cancellation through the factory trait. Cancellation and deadline tests exercise the launcher lifecycle directly. The fixed guest protocol cannot demonstrate containment of every possible hostile workload. No VM escape testing, adversarial fuzzing or independent hypervisor audit was performed. A live objective experiment requires separate authorization and additional conformance tests for its actual input, output and network paths.

## Reproduction

Use an Apple Silicon Mac with Virtualization framework support, Swift, codesign, Python 3 and the Rust toolchain. Place the two authorized Debian files above in `target/vm-qualification/` as `vmlinuz` and `initrd.gz`. The builder verifies both pins before booting. From the repository root run

```sh
mkdir -p target/vm-qualification
swiftc scripts/vm_qualification/launcher.swift -framework Virtualization -o target/vm-qualification/launcher
codesign --force --sign - --entitlements scripts/vm_qualification/entitlements.plist target/vm-qualification/launcher
cargo run -- --qualify-vm
```

The qualification writes `target/vm-qualification/qualification.json`, `result.txt` and `factory-task-report.json`. The initramfs overlay is built from the checked-in synthetic scripts. Runtime hashes and elapsed time can vary because the overlay includes temporary sentinel paths and a listener port. For the protocol unit tests run `python3 -m unittest discover -s tests`.

After a successful qualification, run `cargo run --locked --offline -- --check-vm-preflight` to validate the saved qualification report, pinned kernel and base initrd, fixed result artifact and the factory task's manifest/evidence binding. This command only reads existing files. It launches no VM and writes no output files. It reconstructs the expected manifest digest from the current fixture sources, launcher, config and profile, then checks that digest against the saved task report and evidence.
