---
'bumpthis': minor
---

## pnpm workspaces publish with `pnpm pack`

bumpthis now packs npm packages in a pnpm workspace with `pnpm pack`. Pack scripts such as `prepack` run, and `workspace:` and `catalog:` ranges become real versions in the published package. The new `release-commands.before-publication` command prepares the checkout once before any package is packed.

After the update, a repository with a committed `pnpm-workspace.yaml` that publishes to npm needs pnpm in its release job, and its pack scripts run. Packages with `workspace:` dependencies also need the workspace installed, for example with `argv = ["pnpm", "install", "--frozen-lockfile"]` as the before-publication command. Set `npm-pack = "npm"` to keep packing with npm and scripts disabled.
