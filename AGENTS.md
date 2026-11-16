# Working on ambient-recorder

## Commands

```sh
just build
just check
just run --help
just run-ai recording start --help
RECORDER_VERSION=1.0.0 just release
```

`just check` runs Go vet, module hygiene, formatting checks, race tests and a
build. `just release` also ad-hoc signs, verifies and packages the native Mac
architecture. It does not publish. Compiler outputs belong in `bin/`.

`just dev-bootstrap [dotfiles-directory]` signs and registers a protected local
build through `dotfiles tool dev use` (default project: `~/.dotfiles`). It requires
a dotfiles CLI with development override support; release payloads are preserved.
Use `dotfiles tool dev off ambient-recorder` in that project to resume managed
releases. `just test-bootstrap` runs the portable Bun bootstrap script tests.

## Required grounding

- For documentation organization and maintenance, follow
  [documentation instructions](docs/agents.md).
- Read all applicable skills in full before writing or modifying code. CLI work
  requires cli-best-practices; Go work requires golang; documentation requires
  docs-writer; commits require git-commit.
- Inspect source, dependencies and applicable documentation before acting.
  Verify external API and tool behavior against current upstream documentation.
  Ground status claims in executed checks and retain their logs.
- Prefer approved maintained libraries or native primitives. Use dependencies
  as intended; do not add compatibility layers, stubs or surface imitations.
- Search with `rg` or codegraph. Never use heredocs. Keep temporary files and
  scripts in `.tmp`, retain them for inspection, and use `.workspaces` for
  worktrees based on main. Default temporary scripts to Bun and TypeScript.

## CLI and recording contracts

- Keep the path commands named `config print-file`, `recording print-dir` and
  `recording print-file`. Config and directory queries print one path plus a
  newline in both modes; recording print-file lists every open source file on
  its own line. `config print-file` reports the selected configuration file only
  if it exists, without parsing its contents; a missing file means empty stdout
  and a nonzero exit. `recording print-dir` reports the configured/default
  recording directory. No open recording file means empty stdout and a nonzero
  exit. Current-file inspection must reject stale state after recorder exit.
- Route every path written to stdout or stderr, in both modes, through
  `internal/homepath` so the home directory from `os.UserHomeDir` displays as
  `~`, matching whole segments only. This covers command results, service
  status, native diagnostics, errors, warnings and console logs. Fold for
  display only: filesystem calls, subprocess arguments, plist content
  (`service print` and installed plists), daily diagnostics and command logs
  keep absolute paths.
- Maintain the [usage reference](skills/ambient-recorder/SKILL.md) in the same
  change as any command, argument, flag, default, environment, output or
  side-effect change. Update `last_modified`; verify against the implementation
  and pinned dependencies. The skill output and path tests,
  `TestSkillOmitsNothing` (`SkillOmissions`) and
  `TestSkillTablesMatchCommandTree` must pass.
- Use Cobra and cobra-help-tree v3. Provide the `skill` command and agent-help
  alert only through `HelpOptions.Skill`; keep the skill at
  `skills/ambient-recorder/SKILL.md` and never embed it in the binary. Human help
  must fit terminal width; agent help must start with the skill-reading alert
  and retain untruncated details.
- Record each microphone input channel into its own mono `mic-N` file and
  computer playback into a separate mono `playback` file, automatically without
  a channel setting. Source groups share timestamps and hourly rotation. Keep
  low encoder effort and retain existing source encoders across microphone
  switches. Pad newly appearing channels from the current segment's start;
  retain disappearing channels as silence until rotation. Timestamp filenames
  use nine fractional-second digits followed by the source suffix.
- Configuration uses go-toml and `[input]`/`[output]`. Default microphone preference
  is `*`; unlisted inputs remain eligible. Global `!` exclusions and case-sensitive
  `*` name patterns apply before ordering. Log input connection/disconnection.
- Capture gaps and process downtime remain possible. Do not claim gapless capture
  or crash durability from a successful build or a finalized sample alone.
- Background service startup is at GUI login after reboot, as approved by the
  user. Keep native supervision and distinguish a loaded job from working audio.
- Service status must show the invoked CLI version and the version reported by
  the live service process. Never infer the running version from the binary on
  disk; report an unloaded service as not running and missing identity as unavailable.
- Service status also shows the recording directory, configuration path and
  current source files. Prefer live process values; label saved service paths when live
  values are unavailable. Never infer an active service file from another recorder.

## Verification and boundaries

- Runtime behavior changes require corresponding test-file changes and at least
  90% coverage of changed runtime code; `scripts/` is excluded. Use red/green
  tests, temporarily disable the change to demonstrate failure, then restore it.
  Test behavior rather than constant/configuration mirrors.
- Keep hardware capture opt-in. Never install/start a persistent service as part
  of a build or test. External processing runs only when `output.on_close_command`
  is configured; tests use local commands without uploads or API credentials.
  Calendar integration remains future work.
- Native service tests use unique transient launchd jobs and retained `.tmp`
  plists, without audio capture or installation in `~/Library/LaunchAgents`.
  Never use the production service label in lifecycle tests.
- Ask first before adding any external dependency. Approved CI dependencies are
  checkout v7, setup-go v7, cache v6, upload-artifact v7, download-artifact v8,
  and just 1.58.0. No extra runtime dependencies are authorized by release
  work.
- Never publish releases, tags, packages or deployments without explicit user
  authorization. Authorization applies only to the requested release.
- Do not edit, stage, reset or commit another agent's changes. Pause and inspect
  concurrent staging/index locks; halt and report unowned staged files stalled
  over 60 seconds. Do not fix unrelated failures or change scope without consent.
- Keep AGENTS.md focused on standing instructions. Do not record one-off tasks,
  release authorizations, progress or history. Ask before resolving conflicts
  between standing instructions.
- Report observed bugs, contract gaps or unverified limitations under
  `# DUE DILIGENCE`. Honor the user's stop-and-report directive for forbidden
  solution instructions.

See [contributor instructions](docs/internal/contributing.md) for native capture
design and opt-in live verification.
