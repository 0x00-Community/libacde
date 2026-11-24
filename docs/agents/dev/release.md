# 发版

运行时库不单独发布, 也不发到任何 cargo 源 (所有 crate 都是 `publish = false`). 前端用 path 依赖 (本仓库检出在旁边) 或钉住完整提交号的 git 依赖链它.
版本号写在仓库根 `Cargo.toml` 的 `[workspace.package] version` 和 `acde-api/package.json`, 发版时由前端的发版流程一起改.

## 本仓库、blitz fork、acss 之间的提交号

三处互相钉提交号, 改动按依赖方向逐个推:

- blitz fork (子模块 `vendor/blitz`, `Akira-TL/blitz`) 以 git 依赖取 acss (`Akira-TL/acss`)、taffy (上游 DioxusLabs/taffy) 和本仓库的 `acde-scene` (`scene/`),
  都钉完整提交号.
- 本仓库在根 `Cargo.toml` 的 `[patch."ssh://git@github.com/Akira-TL/libacde-next.git"]` 把 blitz 的 `acde-scene` 换成本检出的 `scene/`,
  所以这里编的时候 blitz 和本仓库用的是同一份场景类型. cargo 解析时仍会取一次 blitz 钉的那个本仓库提交 (连同它的子模块), 那个提交要已推送.
- 改了 `scene/` 里 blitz 用到的接口: 先推本仓库, 再把 blitz 的 `acde-scene` 的 `rev` 改到这个提交并更新 blitz 的 `Cargo.lock`, 推 blitz,
  最后把本仓库的子模块指到新的 blitz 提交.
- 升 acss: 先推 acss, 再改 blitz 里 acss 的 `rev` 和锁文件, 推 blitz, 最后改本仓库的子模块.
