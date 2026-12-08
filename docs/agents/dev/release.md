# 发版

运行时库不单独发布, 也不发到任何 cargo 源 (所有 crate 都是 `publish = false`). 前端用 path 依赖链它: acdes 把本仓库检出在旁边 (`../libacde-next`), acdev-next 以子模块 `vendor/libacde-next` 钉完整提交号.
版本号写在仓库根 `Cargo.toml` 的 `[workspace.package] version` 和 `acde-api/package.json`, 发版时由前端的发版流程一起改.

## 本仓库、blitz fork、acss、acde-scene 之间的提交号

依赖只有一个方向: acde-scene、acss ← blitz fork ← 本仓库. 下游以 git 依赖 (或子模块) 钉上游的完整提交号, 上游不引用下游.

- blitz fork (子模块 `vendor/blitz`, `Akira-TL/blitz`) 以 git 依赖取 acss (`Akira-TL/acss`)、acde-scene (`Akira-TL/acde-scene`) 和 taffy (上游 DioxusLabs/taffy).
- 本仓库以 git 依赖取 acde-scene, 必须和 blitz 钉同一个提交: 两个提交不同时 cargo 会编出两份 acde-scene, blitz 画的场景和本库的类型对不上, 编译报错.
- 升 acde-scene: 先推 acde-scene, 再改 blitz 里它的 `rev` 并更新 blitz 的 `Cargo.lock`, 推 blitz, 最后在本仓库改 `acde-scene` 的 `rev`
  并把子模块指到新的 blitz 提交, 一个提交里改.
- 升 acss: 先推 acss, 再改 blitz 里 acss 的 `rev` 和锁文件, 推 blitz, 最后改本仓库的子模块.

## CES 分支: crates.io 上的 libacde

ces 分支例外: 它以 crates.io 包 `libacde` (版本形如 `1.1.1-ces.N`) 发布, acdev 和 acdes 的 CES 版本钉这个版本.
只经 CI 发: 在 ces 上推带注释的标签 `v<版本>` (和 `ces/Cargo.toml` 的 `version` 一致, 如 `v1.1.1-ces.7`), `.github/workflows/release-ces.yml` 跑 `scripts/release/ces-crate.sh`,
先打包并编译 (`check`), 再用 crates.io 的 trusted publishing 换短期令牌发布 (`publish`), 最后把 crates.io 上的包和标签提交打的包逐字节比对. 不在本机 `cargo publish`.

- 包的清单是 `ces/Cargo.toml` 和锁文件 `ces/Cargo.lock`, 不是根 `Cargo.toml`: 根清单的 git 和 path 依赖 (acde-scene、acde-dirs、acde-wire、blitz fork)
  在这里写成它们发在 crates.io 上的版本 (blitz fork 是 `acde-blitz-*`), 其余依赖和 features 必须和根清单一字不差, 脚本发布前会比对.
- `[package.metadata.ces] source-commit` 在 git 里留空, 脚本填标签所在的提交; acdev 的 `ces-provenance.ts` 以它对子模块提交.
- 发一个版本: 一个提交改 `ces/Cargo.toml` 的 `version` 和 `ces/Cargo.lock` 里 libacde 的版本 (根清单的依赖变了就一起改这两个文件), 推到 ces, 再打标签.
- 标签不能重推. 推之前在本机跑 `scripts/release/ces-crate.sh check <标签>` (要先在本地打好标签).
