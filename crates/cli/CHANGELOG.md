# 0.16.0 (2027-01-01)

## Features

- **cli:** run on zunder and ship signed standalone updates (#366, [728900b](https://github.com/kirchdev/bumpthis/commit/728900b0518a68819753eb296e8fb041a3ce54fb))

# 0.15.1 (2026-12-30)

## Bug fixes

- **actions:** retry the release lookup after publishing (#360, [ca5fb34](https://github.com/kirchdev/bumpthis/commit/ca5fb34923c8516b0f4dabe9f6b06647eee8f809))

# 0.15.0 (2026-12-30)

## Features

- **actions:** expose the confirmed draft tag to release callers (#359, [8008b00](https://github.com/kirchdev/bumpthis/commit/8008b00ee32338214cdc23899e4ea6b76eceed20))

# 0.14.0 (2026-12-29)

## Features

- support current forge, registry and MCP APIs (#349, [bcca661](https://github.com/kirchdev/bumpthis/commit/bcca6616587a2ebdf9047d87450f9813c3773332))
- **cli:** fast-forward integration branches after stable releases (#351, [a2484d1](https://github.com/kirchdev/bumpthis/commit/a2484d179752f176a68fdac848a9640e9e51076a))

## Bug fixes

- **cli:** avoid Node exit hangs in npm commands (#357, [0c8e29f](https://github.com/kirchdev/bumpthis/commit/0c8e29f172d7154c8c5240cd107557cc30056a6a))

## Performance

- **ci:** balance release tests and reuse the forge worker (#354, [bd59e50](https://github.com/kirchdev/bumpthis/commit/bd59e50be75525dbae42e72974483b4d94ec5fc9))

# 0.13.1 (2026-12-29)

## Bug fixes

- **cli:** report safe npm publish error codes and targeted hints (#346, [8abfba3](https://github.com/kirchdev/bumpthis/commit/8abfba390fc3f9c618539cf8ef0f4f8f3b1a9cb7))

# 0.13.0 (2026-12-29)

## Features

- **cli:** publish npm packages and crates in separate registry jobs (#340, [e817a08](https://github.com/kirchdev/bumpthis/commit/e817a080cf3ef7502e0fe8f89be59a3241bfe6f6))

# 0.12.0 (2026-12-23)

## Features

- **release:** stop preparation while the previous release is unpublished (#332, [4c551ca](https://github.com/kirchdev/bumpthis/commit/4c551ca307ce04437f548bc53725820a8dbb5814))

## Bug fixes

- **deps:** bump jsonschema from 0.65.0 to 0.67.0 (#301, [df9fa27](https://github.com/kirchdev/bumpthis/commit/df9fa271851b0cd24788b0636ada55f066930d33))

# 0.11.0 (2026-12-23)

## Features

- **cli:** explain commit and release impact in the agent skill (#322, [873ae26](https://github.com/kirchdev/bumpthis/commit/873ae26e62211bbe384f32e1d3891ec0ad27d66d))

## Fixed issues close with the release

bumpthis now closes the issues that a release fixes when their pull requests merged into an integration branch.

After the update, repositories with `integration-branches` on GitHub or GitLab close and comment on these issues after each stable release. The publishing token needs to write issues. On GitHub that is `issues: write`, which callers of `reusable-release.yml` request with its `close-released-issues` input. Without it, the run reports the missing access and the release still succeeds. Set `close-released-issues = false` to keep the issues open.

## pnpm workspaces publish with `pnpm pack`

bumpthis now packs npm packages in a pnpm workspace with `pnpm pack`. Pack scripts such as `prepack` run, and `workspace:` and `catalog:` ranges become real versions in the published package. The new `release-commands.before-publication` command prepares the checkout once before any package is packed.

After the update, a repository with a committed `pnpm-workspace.yaml` that publishes to npm needs pnpm in its release job, and its pack scripts run. Packages with `workspace:` dependencies also need the workspace installed, for example with `argv = ["pnpm", "install", "--frozen-lockfile"]` as the before-publication command. Set `npm-pack = "npm"` to keep packing with npm and scripts disabled.

# 0.10.0 (2026-12-22)

## Features

- **release:** run the reusable release in an environment the caller names (#311, [91aedb3](https://github.com/kirchdev/bumpthis/commit/91aedb3027563f229616b2eba299e0707b541119))

# 0.9.0 (2026-12-21)

## Features

- exclude manifests from dependency range rewrites (#307, [2408f66](https://github.com/kirchdev/bumpthis/commit/2408f662e98279511266f0bf3e652b91de4996f1))

## Performance

- **ci:** parallelize release tests and reuse unchanged Rust builds (#299, [db36844](https://github.com/kirchdev/bumpthis/commit/db36844f63a11645841176851f077d862f7ddafc))

# 0.8.0 (2026-12-17)

## Features

- **ci:** ship a reusable GitHub release workflow (#294, [7ca6988](https://github.com/kirchdev/bumpthis/commit/7ca698812f57a37d1536da0676cebd8bffe729a1))
- **core:** score unresolved reverts by commit type (#292, [fef3558](https://github.com/kirchdev/bumpthis/commit/fef3558ffb5a0f17f982551ea2e1d4576ebb0971))

# 0.7.1 (2026-12-15)

## Bug fixes

- **cli:** keep direct commits separate in promotion notes ([8ecf7f9](https://github.com/kirchdev/bumpthis/commit/8ecf7f9e914cd820d8f0e665b3b86ca805b1c260))

## Performance

- **ci:** cache Rust builds and narrow Windows coverage ([511a222](https://github.com/kirchdev/bumpthis/commit/511a2223bcda5bedbe5a48cb218ba9d6345565c0))

# 0.7.0 (2026-12-15)

## Features

- **config:** show pull request numbers in release notes ([8dca8fa](https://github.com/kirchdev/bumpthis/commit/8dca8facf03cd812ef3d9b47edf6300698cc5f4c))

# 0.6.8 (2026-12-14)

## Bug fixes

- **cli:** insert releases below the changelog title ([c6cab42](https://github.com/kirchdev/bumpthis/commit/c6cab42fe4c833d9c2897bb4f3d9e5c66162f905))
- **config:** preserve satisfied internal npm ranges ([834e8a4](https://github.com/kirchdev/bumpthis/commit/834e8a407e56365da2522a433d53c4bc3faf90d0))

# 0.6.7 (2026-12-12)

# 0.6.6 (2026-12-12)

## Dependencies

- update bumpthis-config to 0.6.6
- update bumpthis-core to 0.6.6
- update bumpthis-forge to 0.6.6
- update bumpthis-git to 0.6.6
- update bumpthis-mcp to 0.6.6

# 0.6.5 (2026-12-12)

## Bug fixes

- **deps:** bump base64 from 0.22.1 to 0.23.1 ([c4708c6](https://github.com/kirchdev/bumpthis/commit/c4708c6b58204251aa1364860d6e65874f55f676))
- **deps:** bump jsonschema from 0.64.1 to 0.65.0 ([cc844d1](https://github.com/kirchdev/bumpthis/commit/cc844d1427368554ee43c5c29ec7af7294b9e821))

# 0.6.4 (2026-12-12)

# 0.6.3 (2026-12-11)

# 0.6.2 (2026-12-11)

# 0.6.1 (2026-12-11)

# 0.6.0 (2026-12-11)

## Features

- introduce the bumpthis! brand identity ([21648e1](https://github.com/kirchdev/bumpthis/commit/21648e134cdf3a7cf3f073ba83a58beec4ffba28))
- **cli:** add Homebrew installation ([9a06b03](https://github.com/kirchdev/bumpthis/commit/9a06b03420e5fb386601510f602921223b176203))
- **core:** add the pep440 release scheme ([edfb4ee](https://github.com/kirchdev/bumpthis/commit/edfb4eebf19c65576c5466e55da3a9fa9fc4f3c3))
- **core:** add the four-part version scheme ([6492834](https://github.com/kirchdev/bumpthis/commit/6492834dcf8e61cfcc7854130b5b9b32235115a7))
- **core:** add sequential release versions ([8aed676](https://github.com/kirchdev/bumpthis/commit/8aed67671a9f63ed8e22c0b567478f98e308f87f))
- **cli:** render release versions for platform targets ([0a4b4e7](https://github.com/kirchdev/bumpthis/commit/0a4b4e70c3df6e223934b0857ed3bfc9d0e5a4b0))
- **cli:** support configurable CalVer patterns ([00cda79](https://github.com/kirchdev/bumpthis/commit/00cda79e9a25c2b95d6ec63e34f577ef41f095c2))
- **cli:** add version targets for eight ecosystems ([6956235](https://github.com/kirchdev/bumpthis/commit/6956235d4b1400cc4f4cbdc9ad8b65f437ca3d60))

## Bug fixes

- **cli:** avoid executable file races in Homebrew tests ([966b123](https://github.com/kirchdev/bumpthis/commit/966b123dcc080b36ca705eb567394af0de5a721c))

# 0.5.0 (2026-12-08)

## Features

- **cli:** publish a Windows executable ([9cfafeb](https://github.com/kirchdev/bumpthis/commit/9cfafeb98262ed2d7bad0d64d83d59861dd611fd))
- **release:** attach build files without verification evidence ([ffb6bfa](https://github.com/kirchdev/bumpthis/commit/ffb6bfa6a6e158321e7b071270fd22194d92254c))
- **cli:** publish to npm and crates.io without a stored token ([5bb61f5](https://github.com/kirchdev/bumpthis/commit/5bb61f5e819027605baf01b0a2f5cb7fb9853e86))
- **changelog:** support custom release note templates ([20ff0ef](https://github.com/kirchdev/bumpthis/commit/20ff0efec5f04b8d04d4abab0082e03060d073e6))
- **release:** comment on released pull requests and closed issues ([fb879d6](https://github.com/kirchdev/bumpthis/commit/fb879d6225eb7c14f799f9226d3cef490c9912f4))
- **git:** correct pending release entries from later commits ([c4dd3d4](https://github.com/kirchdev/bumpthis/commit/c4dd3d4600957e2c63d02a6cf52edbb1f4996fef))
- **release:** raise the bump when a Rust API check requires it ([0f0e44f](https://github.com/kirchdev/bumpthis/commit/0f0e44f34dd4882b28cf847a947b17d333740ada))
- complete managed releases on Bitbucket Cloud ([1bc7419](https://github.com/kirchdev/bumpthis/commit/1bc7419468f951157ffab49d433df29f0d4fdd62))
- **cli:** publish snapshot and nightly packages ([a62991b](https://github.com/kirchdev/bumpthis/commit/a62991bb83b766d79aa00af5709bdd07596ca396))
- **release:** support committed change files ([dcecbb0](https://github.com/kirchdev/bumpthis/commit/dcecbb0bcbac5e018043fb0a84ba06f0244446a3))
- **cli:** preview release pull requests and publication ([0b76430](https://github.com/kirchdev/bumpthis/commit/0b764301ce872d8bf5ead1a903b220c931850e40))
- **release:** run commands before the release commit and after publication ([55744c0](https://github.com/kirchdev/bumpthis/commit/55744c09e45299e9984c1d2e0341262fa9ca6774))
- **release:** release directly without a release pull request ([34d8ae4](https://github.com/kirchdev/bumpthis/commit/34d8ae4bf5ad8d30a001839a77bf04354680f043))
- **cli:** support all commands on Windows ([40b2219](https://github.com/kirchdev/bumpthis/commit/40b22190065851678cf49f91060128d8863d6c4a))
- support all release flows on Bitbucket Cloud ([db75072](https://github.com/kirchdev/bumpthis/commit/db75072957de37e672aabf3308ec760709ed1395))
- **config:** add the plugin foundation ([d70a9d0](https://github.com/kirchdev/bumpthis/commit/d70a9d0e662c70facfae55e9ba12d34eef5c4d28))
- **release:** publish through registry plugins, with PyPI as the first one ([b21e4b3](https://github.com/kirchdev/bumpthis/commit/b21e4b3de600ae684d2ff7b57a1afe915624df0c))
- **config:** update version files through plugins ([049bc99](https://github.com/kirchdev/bumpthis/commit/049bc99e13073048a7f21a944c5972187ce0fefb))
- translate other commit formats through plugins ([2e9c635](https://github.com/kirchdev/bumpthis/commit/2e9c635d083b755d93bc34e59ac1df1daa5ad619))
- **cli:** install bumpthis from npm and crates.io ([50c096e](https://github.com/kirchdev/bumpthis/commit/50c096eb037f08dc128e78da77d92032db480f38))

## Bug fixes

- publish previews and print plain paths on Windows ([18b47f8](https://github.com/kirchdev/bumpthis/commit/18b47f883e901bfe0f6525e92dd8aca5e047ac54))

# 0.4.0 (2026-12-08)

## Features

- **cli:** publish binaries for macOS on Apple silicon and Intel ([caccfe3](https://github.com/kirchdev/bumpthis/commit/caccfe35e92b591a476de52c54afad856bf97161))

# 0.3.0 (2026-12-08)

## Features

- **changelog:** list updated dependencies when nothing else changed ([b23749f](https://github.com/kirchdev/bumpthis/commit/b23749fcab88704f5bdaf20e9ae29b89430f3737))

## Bug fixes

- **release:** continue when a new release is not listed yet ([c514998](https://github.com/kirchdev/bumpthis/commit/c51499820ee284e29c3000e2a7f334db4cb78712))

# 0.2.0 (2026-12-08)

## Features

- **release:** name the component in release titles and link its changes ([947a88e](https://github.com/kirchdev/bumpthis/commit/947a88eac7884222b6e098c90b992dfe7271a7e5))

## Bug fixes

- **release:** leave the version heading out of release notes ([4966246](https://github.com/kirchdev/bumpthis/commit/4966246b8ee4d2e630b7917368b5a3e4a3704913))

# 0.1.0 (2026-12-07)

## Features

- **core:** add actionable diagnostics ([fa24363](https://github.com/kirchdev/bumpthis/commit/fa24363d5fa8c6fe6338a45a18a1b4f0d676227b))
- **config:** dispatch explicit version-files by updater ([48a3dbe](https://github.com/kirchdev/bumpthis/commit/48a3dbeb2e1e116b0dce53e1faf5fbcd7016dd03))
- **cli:** expose release records and write CI prediction outputs ([5d0e2df](https://github.com/kirchdev/bumpthis/commit/5d0e2dfc99191fc6e74403493dbac41966609ef8))
- **release:** show the changelog in the release pull request ([52e0b82](https://github.com/kirchdev/bumpthis/commit/52e0b821f4ac9549c5b6a716194acff194cc5fa1))
- **changelog:** link commits and move the managed note to the end ([90978ad](https://github.com/kirchdev/bumpthis/commit/90978ad9e9c6e25cffa5a754acd4dfd557b67acf))
- **config:** release changed components on a shared version line ([2d6245a](https://github.com/kirchdev/bumpthis/commit/2d6245a27c1a82ddbd118508a60e56b10805ca6f))
- **release:** sign managed commits as a selected GitHub App ([77f23cc](https://github.com/kirchdev/bumpthis/commit/77f23cc92ae019652d944a6bfa42e5b1b748dfc4))

## Bug fixes

- **deps:** update dependencies and reorganize the documentation ([116246e](https://github.com/kirchdev/bumpthis/commit/116246e34e52f0f32fc3b1c65877012cd855f066))
