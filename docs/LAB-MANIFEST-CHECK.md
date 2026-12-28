# Lab manifest preflight

The initial implementation validates the shape and numeric bounds of a networkless synthetic manifest. Run the read-only check from the factory root.

```sh
cargo run --locked --offline -- --check-lab-manifest examples/lab-manifest/synthetic.json
```

The output includes the SHA-256 of the exact input bytes. The example contains placeholder identities and hashes. Both `authorization_verified` and `execution_ready` are always false.

This check does not resolve artifact identities, verify effective policy or scope attenuation, authenticate or consume a decision, enforce limits, materialize inputs or start a worker. The manifest format is an initial subset of the design. A protected controller and independently reviewed authorization and teardown mechanisms remain necessary before lab dispatch.

The security profile stays mock-only. No scheduler integration is enabled.
