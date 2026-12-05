# 发版

前端用 path 依赖链运行时库: acdes 把本仓库检出在旁边 (`../libacde-next`), acdev-next 以子模块 `vendor/libacde-next` 钉完整提交号.
版本号写在仓库根 `Cargo.toml` 的 `[workspace.package] version` 和 `acde-api/package.json`, 发版时由前端的发版流程一起改.

## npm

SDK 发到 npm 叫 `@dopame/acde-api` (1.x 还没发), 版本同上 (两处不一致时打包脚本拒绝). 打包 (`scripts/acde-api/pack.ts`)、检查 (`scripts/acde-api/check.sh`)、
谁发和发布命令见 `docs/agents/acde-api.md`「发版」.

## crates.io

libacde 和编进它的几个 crate 也发在 crates.io. 仓库里的 crate 仍是 `publish = false`, 依赖仍是 git / path: `scripts/crates.py`
把源码放到仓库外、改写清单再发, 仓库不动.

- `python3 scripts/crates.py plan`: 要发的 crate、各自的版本、crates.io 上有没有.
- `python3 scripts/crates.py stage DIR`: 把 libacde (HEAD)、blitz fork (子模块指的提交)、acss 和 acde-scene (钉的提交) 放进 DIR,
  改写清单: git 依赖换成指向放好的那份的 path 依赖加精确版本, 去掉 `publish = false`, repository 写本仓库, libacde 加 description.
- `python3 scripts/crates.py check DIR`: cargo check 放好的 libacde, 再去掉 `[patch.crates-io]` 查一次.
- 先 `cargo login` (一次, token 只在 cargo 自己的 credentials 里), 再 `python3 scripts/crates.py publish DIR`: 按依赖顺序发
  crates.io 上还没有的版本.

版本: libacde、acde-dirs、acde-wire 用工作区的版本; 钉提交的 crate 发成 `<版本>-git.<提交号前 7 位>` (版本本来是预发布的接
`.git.<…>`, 如 blitz fork 的 `0.3.0-beta.5.git.cd2d7ac`), 一个版本号只对应一个提交, 所以发版前先推上游、钉好提交 (下一节).
blitz fork 的 crate 在 crates.io 上叫 `acde-blitz-*` (`blitz-*` 是上游的), 依赖方以 `package =` 保留原名, 代码不改; acss_taffy、
debug_timer 不改名. taffy 是上游的提交, 以 `acde-taffy` 手工发 (lib 名仍是 `taffy`): 钉的提交变了要先手工发新的, 脚本只检查它在.
crates.io 上的版本删不掉、不能重发, 只能 yank.

从 crates.io 用 libacde 的人要知道两件事: 编它要有 bun (`build.rs` 用它打包 `js/`, 或以 `ACDEV_BUN` 指定); `[patch.crates-io]`
(`vendor/wgpu-hal`、`vendor/fontique`) 不随包走, 不在自己的根写同样的 patch 也能编, 只是用的是两个 crate 的原版 (改了什么见
`docs/agents/graphics/vendor.md`).

## 本仓库、blitz fork、acss、acde-scene 之间的提交号

依赖只有一个方向: acde-scene、acss ← blitz fork ← 本仓库. 下游以 git 依赖 (或子模块) 钉上游的完整提交号, 上游不引用下游.

- blitz fork (子模块 `vendor/blitz`, `Akira-TL/blitz`) 以 git 依赖取 acss (`Akira-TL/acss`)、acde-scene (`Akira-TL/acde-scene`) 和 taffy (上游 DioxusLabs/taffy).
- 本仓库以 git 依赖取 acde-scene, 必须和 blitz 钉同一个提交: 两个提交不同时 cargo 会编出两份 acde-scene, blitz 画的场景和本库的类型对不上, 编译报错.
- 升 acde-scene: 先推 acde-scene, 再改 blitz 里它的 `rev` 并更新 blitz 的 `Cargo.lock`, 推 blitz, 最后在本仓库改 `acde-scene` 的 `rev`
  并把子模块指到新的 blitz 提交, 一个提交里改.
- 升 acss: 先推 acss, 再改 blitz 里 acss 的 `rev` 和锁文件, 推 blitz, 最后改本仓库的子模块.
