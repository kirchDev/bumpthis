# 0.12.0 (2026-12-23)

## Features

- **release:** stop preparation while the previous release is unpublished (#332, [4c551ca](https://github.com/kirchdev/bumpthis/commit/4c551ca307ce04437f548bc53725820a8dbb5814))

# 0.9.0 (2026-12-21)

## Features

- exclude manifests from dependency range rewrites (#307, [2408f66](https://github.com/kirchdev/bumpthis/commit/2408f662e98279511266f0bf3e652b91de4996f1))

# 0.8.0 (2026-12-17)

## Features

- **core:** score unresolved reverts by commit type (#292, [fef3558](https://github.com/kirchdev/bumpthis/commit/fef3558ffb5a0f17f982551ea2e1d4576ebb0971))

# 0.7.1 (2026-12-15)

## Bug fixes

- **cli:** keep direct commits separate in promotion notes ([8ecf7f9](https://github.com/kirchdev/bumpthis/commit/8ecf7f9e914cd820d8f0e665b3b86ca805b1c260))

# 0.7.0 (2026-12-15)

## Features

- **cli:** publish merge-aware pull request preview checks ([b496cab](https://github.com/kirchdev/bumpthis/commit/b496cab40fdc87656793561592f8d8cb50fece9e))

# 0.6.6 (2026-12-12)

## Dependencies

- update bumpthis-core to 0.6.6

# 0.6.0 (2026-12-11)

## Features

- **core:** add the pep440 release scheme ([edfb4ee](https://github.com/kirchdev/bumpthis/commit/edfb4eebf19c65576c5466e55da3a9fa9fc4f3c3))
- **core:** add the four-part version scheme ([6492834](https://github.com/kirchdev/bumpthis/commit/6492834dcf8e61cfcc7854130b5b9b32235115a7))
- **core:** add sequential release versions ([8aed676](https://github.com/kirchdev/bumpthis/commit/8aed67671a9f63ed8e22c0b567478f98e308f87f))
- **cli:** support configurable CalVer patterns ([00cda79](https://github.com/kirchdev/bumpthis/commit/00cda79e9a25c2b95d6ec63e34f577ef41f095c2))

# 0.5.0 (2026-12-08)

## Features

- **git:** correct pending release entries from later commits ([c4dd3d4](https://github.com/kirchdev/bumpthis/commit/c4dd3d4600957e2c63d02a6cf52edbb1f4996fef))
- **release:** support committed change files ([dcecbb0](https://github.com/kirchdev/bumpthis/commit/dcecbb0bcbac5e018043fb0a84ba06f0244446a3))
- **release:** run commands before the release commit and after publication ([55744c0](https://github.com/kirchdev/bumpthis/commit/55744c09e45299e9984c1d2e0341262fa9ca6774))
- **config:** add the plugin foundation ([d70a9d0](https://github.com/kirchdev/bumpthis/commit/d70a9d0e662c70facfae55e9ba12d34eef5c4d28))
- **config:** update version files through plugins ([049bc99](https://github.com/kirchdev/bumpthis/commit/049bc99e13073048a7f21a944c5972187ce0fefb))
- translate other commit formats through plugins ([2e9c635](https://github.com/kirchdev/bumpthis/commit/2e9c635d083b755d93bc34e59ac1df1daa5ad619))
- **cli:** install bumpthis from npm and crates.io ([50c096e](https://github.com/kirchdev/bumpthis/commit/50c096eb037f08dc128e78da77d92032db480f38))

# 0.4.0 (2026-12-08)

## Bug fixes

- **git:** support Git versions before 2.44 ([7c933c2](https://github.com/kirchdev/bumpthis/commit/7c933c2113b6b09aeb56dd3869a29570be393426))

# 0.2.0 (2026-12-08)

## Features

- **release:** name the component in release titles and link its changes ([947a88e](https://github.com/kirchdev/bumpthis/commit/947a88eac7884222b6e098c90b992dfe7271a7e5))

# 0.1.0 (2026-12-07)

## Features

- **git:** read release state from reachable tags ([0028c64](https://github.com/kirchdev/bumpthis/commit/0028c64e9fe8b5cc7538344a3c577eee456ef2fb))
- **release:** support drafts, moving major tags and signoff ([98b6c5d](https://github.com/kirchdev/bumpthis/commit/98b6c5dc0669a17ac31a823ddd59a3b1cc861a0d))
