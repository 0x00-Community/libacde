# libacde

[English](README.md) · 简体中文

libacde 是 acde 的运行时库. 在 acde 里, 桌面本身和每个应用都是网页. 它内嵌 V8 跑 JavaScript, 用自己的 DOM
([Blitz](https://github.com/DioxusLabs/blitz) 的 fork) 排版, 经 wgpu 和 vello 在 GPU 上绘制, 并给页面提供网页存储、媒体、
WebGL / WebGPU 和 `acde:` 系统模块.

各部分之间的契约也归它: 包清单及其规则、窗口模型、桌面包、SDK 类型声明 `@acde/api` 和 `acde_*` 协议.

## 前端

libacde 是 Rust 包 `libacde` (库名 `acde`), 编成 rlib 和带头文件 `include/acde.h` 的 C 库. 两个前端链接它:

- **[acdev](https://github.com/0x00-Community/acdev)**: 开发用的运行时, Linux、macOS、Windows 上的宿主窗口, 以及命令行 `acdev`.
- **acdes**: Dopame OS 在 Linux 上的系统态运行时 (Wayland 合成器、DRM/KMS、会话、RDP).

平台相关的代码只经接口进来 (`src/host` 的 `Platform` / `Window`), 所以同一套运行时既能跑完整的系统会话, 也能在别的桌面上开一个窗口.

## Web API 保持标准

- DOM、`window`、`fetch`、`localStorage`、事件、Web Audio、WebGPU 等的行为、签名、事件和错误都照标准. 标准对象上不加私有的方法、
  字段或事件. 还没做的是缺口, 不做形似的替代.
- 只有两个全局: `window` (兼容 web) 和 `globalThis` (兼容 Node). 没有 `acde` 全局.
- 系统能力只经 `acde:` 内置模块, 像 `node:fs` 那样 import. 它们注入到页面自己的 V8 isolate 里, 页面能 import 哪些由清单的
  `capabilities` 决定.

```js
import { fs } from 'acde:fs'
import self from 'acde:window'
```

## 构建

```sh
git clone --recurse-submodules https://github.com/0x00-Community/libacde.git
cd libacde
cargo build
```

Blitz fork (`vendor/blitz`) 和它用的 acss 是 GitHub 上的私有仓库, 经 SSH 拉取. 场景 crate 在本仓库的 `scene/`.
构建还要有 bun: `build.rs` 把 `js/` 打包进二进制. 细节见 [docs/agents/dev/build-run.md](docs/agents/dev/build-run.md).

### 分支

| 分支 | JavaScript 引擎 | 构建 |
| --- | --- | --- |
| `main` | V8 | `cargo build` |
| `for-j8` | 只有 [j8](https://github.com/0x00-Community/j8); Windows on Arm 用这个分支 | `cargo build` (默认 feature `engine-j8`) |

`for-j8` 是 `main` 加上 j8 的提交; 每次推送 `main` 后都合并进 `for-j8`. acdev 的 `main` 钉本仓库的 `main`, 它的 `for-j8` 钉 `for-j8`.

## 文档

- 第一次接触: [docs/humans.md](docs/humans.md).
- 权威说明, 和代码同步: [docs/agents.md](docs/agents.md). 先读 [docs/agents/runtime/architecture.md](docs/agents/runtime/architecture.md);
  哪个目录管什么见 [docs/agents/runtime/layout.md](docs/agents/runtime/layout.md).
- 写桌面和应用用的 SDK 类型: [`acde-api/`](acde-api).

## 许可证

[AGPL-3.0-only](LICENSE). `vendor/` 下的第三方代码 (包括 Blitz fork) 和 `src/napi` 保留各自原来的许可证和版权声明, 见这些目录里的许可证文件.
