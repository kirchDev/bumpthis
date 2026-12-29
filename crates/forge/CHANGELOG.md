# 0.14.0 (2026-12-29)

## Features

- support current forge, registry and MCP APIs (#349, [bcca661](https://github.com/kirchdev/bumpthis/commit/bcca6616587a2ebdf9047d87450f9813c3773332))
- **cli:** fast-forward integration branches after stable releases (#351, [a2484d1](https://github.com/kirchdev/bumpthis/commit/a2484d179752f176a68fdac848a9640e9e51076a))

# 0.12.0 (2026-12-23)

## Features

- **release:** stop preparation while the previous release is unpublished (#332, [4c551ca](https://github.com/kirchdev/bumpthis/commit/4c551ca307ce04437f548bc53725820a8dbb5814))

# 0.11.0 (2026-12-23)

## Features

- **release:** close fixed issues that a release ships from an integration branch (#321, [fcdd7ff](https://github.com/kirchdev/bumpthis/commit/fcdd7ff9505e2778084a0a42f1efddd5c4a22fd7))

# 0.9.0 (2026-12-21)

## Dependencies

- update bumpthis-git to 0.9.0

# 0.8.0 (2026-12-17)

## Dependencies

- update bumpthis-core to 0.8.0
- update bumpthis-git to 0.8.0

# 0.7.1 (2026-12-15)

## Bug fixes

- **cli:** keep direct commits separate in promotion notes ([8ecf7f9](https://github.com/kirchdev/bumpthis/commit/8ecf7f9e914cd820d8f0e665b3b86ca805b1c260))

# 0.7.0 (2026-12-15)

## Features

- **cli:** publish merge-aware pull request preview checks ([b496cab](https://github.com/kirchdev/bumpthis/commit/b496cab40fdc87656793561592f8d8cb50fece9e))

# 0.6.6 (2026-12-12)

## Dependencies

- update bumpthis-core to 0.6.6
- update bumpthis-git to 0.6.6

# 0.6.5 (2026-12-12)

## Bug fixes

- **deps:** bump base64 from 0.22.1 to 0.23.1 ([c4708c6](https://github.com/kirchdev/bumpthis/commit/c4708c6b58204251aa1364860d6e65874f55f676))

# 0.6.0 (2026-12-11)

## Features

- **core:** add the pep440 release scheme ([edfb4ee](https://github.com/kirchdev/bumpthis/commit/edfb4eebf19c65576c5466e55da3a9fa9fc4f3c3))

## Bug fixes

- **forge:** wait for newly created release tags ([ca86db0](https://github.com/kirchdev/bumpthis/commit/ca86db00a740270012fe88b974b9c090e1f2bb20))

# 0.5.0 (2026-12-08)

## Features

- **release:** attach build files without verification evidence ([ffb6bfa](https://github.com/kirchdev/bumpthis/commit/ffb6bfa6a6e158321e7b071270fd22194d92254c))
- **release:** comment on released pull requests and closed issues ([fb879d6](https://github.com/kirchdev/bumpthis/commit/fb879d6225eb7c14f799f9226d3cef490c9912f4))
- **release:** raise the bump when a Rust API check requires it ([0f0e44f](https://github.com/kirchdev/bumpthis/commit/0f0e44f34dd4882b28cf847a947b17d333740ada))
- complete managed releases on Bitbucket Cloud ([1bc7419](https://github.com/kirchdev/bumpthis/commit/1bc7419468f951157ffab49d433df29f0d4fdd62))
- **cli:** publish snapshot and nightly packages ([a62991b](https://github.com/kirchdev/bumpthis/commit/a62991bb83b766d79aa00af5709bdd07596ca396))
- **release:** support committed change files ([dcecbb0](https://github.com/kirchdev/bumpthis/commit/dcecbb0bcbac5e018043fb0a84ba06f0244446a3))
- **cli:** preview release pull requests and publication ([0b76430](https://github.com/kirchdev/bumpthis/commit/0b764301ce872d8bf5ead1a903b220c931850e40))
- **release:** run commands before the release commit and after publication ([55744c0](https://github.com/kirchdev/bumpthis/commit/55744c09e45299e9984c1d2e0341262fa9ca6774))
- **release:** release directly without a release pull request ([34d8ae4](https://github.com/kirchdev/bumpthis/commit/34d8ae4bf5ad8d30a001839a77bf04354680f043))
- **cli:** support all commands on Windows ([40b2219](https://github.com/kirchdev/bumpthis/commit/40b22190065851678cf49f91060128d8863d6c4a))
- support all release flows on Bitbucket Cloud ([db75072](https://github.com/kirchdev/bumpthis/commit/db75072957de37e672aabf3308ec760709ed1395))
- **cli:** install bumpthis from npm and crates.io ([50c096e](https://github.com/kirchdev/bumpthis/commit/50c096eb037f08dc128e78da77d92032db480f38))

## Bug fixes

- publish previews and print plain paths on Windows ([18b47f8](https://github.com/kirchdev/bumpthis/commit/18b47f883e901bfe0f6525e92dd8aca5e047ac54))

# 0.4.0 (2026-12-08)

## Dependencies

- update bumpthis-git to 0.4.0

# 0.3.0 (2026-12-08)

## Bug fixes

- **release:** continue when a new release is not listed yet ([c514998](https://github.com/kirchdev/bumpthis/commit/c51499820ee284e29c3000e2a7f334db4cb78712))

# 0.2.0 (2026-12-08)

## Features

- **release:** name the component in release titles and link its changes ([947a88e](https://github.com/kirchdev/bumpthis/commit/947a88eac7884222b6e098c90b992dfe7271a7e5))

## Bug fixes

- **release:** leave the version heading out of release notes ([4966246](https://github.com/kirchdev/bumpthis/commit/4966246b8ee4d2e630b7917368b5a3e4a3704913))

# 0.1.0 (2026-12-07)

## Features

- **forge:** add GitHub release operations ([e662981](https://github.com/kirchdev/bumpthis/commit/e66298165691f1cfe43d62cb2a32839d6b48c83d))
- **release:** support drafts, moving major tags and signoff ([98b6c5d](https://github.com/kirchdev/bumpthis/commit/98b6c5dc0669a17ac31a823ddd59a3b1cc861a0d))
- **ci:** run native predictions and GitHub pull request previews ([b2bd2c3](https://github.com/kirchdev/bumpthis/commit/b2bd2c33dea34d9da5552ff34efb3dede3400c83))
- **release:** show the changelog in the release pull request ([52e0b82](https://github.com/kirchdev/bumpthis/commit/52e0b821f4ac9549c5b6a716194acff194cc5fa1))
- **changelog:** link commits and move the managed note to the end ([90978ad](https://github.com/kirchdev/bumpthis/commit/90978ad9e9c6e25cffa5a754acd4dfd557b67acf))
- **release:** sign managed commits as a selected GitHub App ([77f23cc](https://github.com/kirchdev/bumpthis/commit/77f23cc92ae019652d944a6bfa42e5b1b748dfc4))

## Bug fixes

- **forge:** accept GitHub Actions tokens for managed writes ([edb19b4](https://github.com/kirchdev/bumpthis/commit/edb19b44f21935ecfdf30affa18456adaa9c7772))
