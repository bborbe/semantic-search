# Definition of Done

- [ ] `make precommit` passes: format, clippy without warnings, all tests
- [ ] New or changed behaviour has a test; what clients see over HTTP or MCP is covered in `tests/server.rs`
- [ ] No `unwrap` or `expect` on input, files or the network, and no `unsafe` without a `SAFETY` comment
- [ ] Errors carry context (`anyhow::Context`) and are logged, not swallowed
- [ ] Public items have doc comments
- [ ] No new dependency without a reason
- [ ] `docs/design/behaviour.md` is updated if behaviour changes, `README.md` if usage changes
- [ ] `CHANGELOG.md` has a bullet under `## Unreleased` for a change users notice
