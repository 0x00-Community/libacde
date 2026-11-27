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
