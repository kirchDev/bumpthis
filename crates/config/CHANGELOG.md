# 0.14.0 (2026-12-29)

## Features

- support current forge, registry and MCP APIs (#349, [bcca661](https://github.com/kirchdev/bumpthis/commit/bcca6616587a2ebdf9047d87450f9813c3773332))
- **cli:** fast-forward integration branches after stable releases (#351, [a2484d1](https://github.com/kirchdev/bumpthis/commit/a2484d179752f176a68fdac848a9640e9e51076a))

# 0.12.0 (2026-12-23)

## Bug fixes

- **deps:** bump jsonschema from 0.65.0 to 0.67.0 (#301, [df9fa27](https://github.com/kirchdev/bumpthis/commit/df9fa271851b0cd24788b0636ada55f066930d33))

# 0.11.0 (2026-12-23)

## Features

- **release:** close fixed issues that a release ships from an integration branch (#321, [fcdd7ff](https://github.com/kirchdev/bumpthis/commit/fcdd7ff9505e2778084a0a42f1efddd5c4a22fd7))
- **release:** publish pnpm workspaces with their pack scripts (#323, [a3c0a4f](https://github.com/kirchdev/bumpthis/commit/a3c0a4fd0f4bb2610e1a954b8cee05e64e054ab0))

# 0.9.0 (2026-12-21)

## Features

- exclude manifests from dependency range rewrites (#307, [2408f66](https://github.com/kirchdev/bumpthis/commit/2408f662e98279511266f0bf3e652b91de4996f1))

# 0.8.0 (2026-12-17)

## Features

- **ci:** ship a reusable GitHub release workflow (#294, [7ca6988](https://github.com/kirchdev/bumpthis/commit/7ca698812f57a37d1536da0676cebd8bffe729a1))

# 0.7.1 (2026-12-15)

## Bug fixes

- **cli:** keep direct commits separate in promotion notes ([8ecf7f9](https://github.com/kirchdev/bumpthis/commit/8ecf7f9e914cd820d8f0e665b3b86ca805b1c260))

# 0.7.0 (2026-12-15)

## Features

- **config:** show pull request numbers in release notes ([8dca8fa](https://github.com/kirchdev/bumpthis/commit/8dca8facf03cd812ef3d9b47edf6300698cc5f4c))

# 0.6.8 (2026-12-14)

## Bug fixes

- **config:** preserve satisfied internal npm ranges ([834e8a4](https://github.com/kirchdev/bumpthis/commit/834e8a407e56365da2522a433d53c4bc3faf90d0))

# 0.6.6 (2026-12-12)

## Dependencies

- update bumpthis-core to 0.6.6
- update bumpthis-git to 0.6.6

# 0.6.5 (2026-12-12)

## Bug fixes

- **deps:** bump dirs from 6.0.0 to 7.0.0 ([c09ffec](https://github.com/kirchdev/bumpthis/commit/c09ffec9d04f82531878aa0faf22b92a48aad622))
- **deps:** bump jsonschema from 0.64.1 to 0.65.0 ([cc844d1](https://github.com/kirchdev/bumpthis/commit/cc844d1427368554ee43c5c29ec7af7294b9e821))

# 0.6.0 (2026-12-11)

## Features

- **core:** add the pep440 release scheme ([edfb4ee](https://github.com/kirchdev/bumpthis/commit/edfb4eebf19c65576c5466e55da3a9fa9fc4f3c3))
- **core:** add the four-part version scheme ([6492834](https://github.com/kirchdev/bumpthis/commit/6492834dcf8e61cfcc7854130b5b9b32235115a7))
- **core:** add sequential release versions ([8aed676](https://github.com/kirchdev/bumpthis/commit/8aed67671a9f63ed8e22c0b567478f98e308f87f))
- **cli:** render release versions for platform targets ([0a4b4e7](https://github.com/kirchdev/bumpthis/commit/0a4b4e70c3df6e223934b0857ed3bfc9d0e5a4b0))
- **cli:** support configurable CalVer patterns ([00cda79](https://github.com/kirchdev/bumpthis/commit/00cda79e9a25c2b95d6ec63e34f577ef41f095c2))
- **cli:** add version targets for eight ecosystems ([6956235](https://github.com/kirchdev/bumpthis/commit/6956235d4b1400cc4f4cbdc9ad8b65f437ca3d60))

# 0.5.0 (2026-12-08)

## Features

- **release:** attach build files without verification evidence ([ffb6bfa](https://github.com/kirchdev/bumpthis/commit/ffb6bfa6a6e158321e7b071270fd22194d92254c))
- **cli:** publish to npm and crates.io without a stored token ([5bb61f5](https://github.com/kirchdev/bumpthis/commit/5bb61f5e819027605baf01b0a2f5cb7fb9853e86))
- **changelog:** support custom release note templates ([20ff0ef](https://github.com/kirchdev/bumpthis/commit/20ff0efec5f04b8d04d4abab0082e03060d073e6))
- **release:** comment on released pull requests and closed issues ([fb879d6](https://github.com/kirchdev/bumpthis/commit/fb879d6225eb7c14f799f9226d3cef490c9912f4))
- **config:** provide a JSON schema for the configuration ([26ea631](https://github.com/kirchdev/bumpthis/commit/26ea6316cca0f7b0774adaa491ac37535c61d4c3))
- **release:** raise the bump when a Rust API check requires it ([0f0e44f](https://github.com/kirchdev/bumpthis/commit/0f0e44f34dd4882b28cf847a947b17d333740ada))
- **cli:** publish snapshot and nightly packages ([a62991b](https://github.com/kirchdev/bumpthis/commit/a62991bb83b766d79aa00af5709bdd07596ca396))
- **release:** support committed change files ([dcecbb0](https://github.com/kirchdev/bumpthis/commit/dcecbb0bcbac5e018043fb0a84ba06f0244446a3))
- **cli:** preview release pull requests and publication ([0b76430](https://github.com/kirchdev/bumpthis/commit/0b764301ce872d8bf5ead1a903b220c931850e40))
- **release:** run commands before the release commit and after publication ([55744c0](https://github.com/kirchdev/bumpthis/commit/55744c09e45299e9984c1d2e0341262fa9ca6774))
- **cli:** support all commands on Windows ([40b2219](https://github.com/kirchdev/bumpthis/commit/40b22190065851678cf49f91060128d8863d6c4a))
- **config:** add the plugin foundation ([d70a9d0](https://github.com/kirchdev/bumpthis/commit/d70a9d0e662c70facfae55e9ba12d34eef5c4d28))
- **release:** publish through registry plugins, with PyPI as the first one ([b21e4b3](https://github.com/kirchdev/bumpthis/commit/b21e4b3de600ae684d2ff7b57a1afe915624df0c))
- **config:** update version files through plugins ([049bc99](https://github.com/kirchdev/bumpthis/commit/049bc99e13073048a7f21a944c5972187ce0fefb))
- translate other commit formats through plugins ([2e9c635](https://github.com/kirchdev/bumpthis/commit/2e9c635d083b755d93bc34e59ac1df1daa5ad619))
- **cli:** install bumpthis from npm and crates.io ([50c096e](https://github.com/kirchdev/bumpthis/commit/50c096eb037f08dc128e78da77d92032db480f38))

## Bug fixes

- publish previews and print plain paths on Windows ([18b47f8](https://github.com/kirchdev/bumpthis/commit/18b47f883e901bfe0f6525e92dd8aca5e047ac54))

# 0.4.0 (2026-12-08)

## Dependencies

- update bumpthis-git to 0.4.0

# 0.2.0 (2026-12-08)

## Features

- **release:** name the component in release titles and link its changes ([947a88e](https://github.com/kirchdev/bumpthis/commit/947a88eac7884222b6e098c90b992dfe7271a7e5))

# 0.1.0 (2026-12-07)

## Features

- **config:** load release settings from the repository ([4bf6f5e](https://github.com/kirchdev/bumpthis/commit/4bf6f5e522b362de0005d91b17ca56450299aeee))
- **config:** dispatch explicit version-files by updater ([48a3dbe](https://github.com/kirchdev/bumpthis/commit/48a3dbeb2e1e116b0dce53e1faf5fbcd7016dd03))
- **config:** release changed components on a shared version line ([2d6245a](https://github.com/kirchdev/bumpthis/commit/2d6245a27c1a82ddbd118508a60e56b10805ca6f))

## Bug fixes

- **deps:** update dependencies and reorganize the documentation ([116246e](https://github.com/kirchdev/bumpthis/commit/116246e34e52f0f32fc3b1c65877012cd855f066))
