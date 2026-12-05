# @dopame/acde-api

The acde SDK: type declarations for apps and desktops that run on the acde runtime. It has no JavaScript. It describes what
the runtime gives a page: the `acde:*` modules it injects, the package manifest, `acde.config.jsonc`, services, capabilities,
and the page objects and events.

## Install

Projects keep the import name `@acde/api` through an npm alias:

```json
{
  "devDependencies": {
    "@acde/api": "npm:@dopame/acde-api@^1.2.0"
  }
}
```

## Use

An app page gets the types of the modules apps may import:

```ts
/// <reference types="@acde/api/app" />
import type { AppManifest } from '@acde/api/app'
import { fs } from 'acde:fs'

const { entries } = await fs.list('home')
```

| Entry | What it declares |
| --- | --- |
| `@acde/api/app` | every type, and the `acde:*` modules an app may import |
| `@acde/api/shell` | the same, plus the shell modules a desktop and its own apps may import (`acde:windows`, `acde:session` …) |
| `@acde/api` | every type and every `acde:*` module, for tools that work on any package |

Use one entry per project. `app` and `shell` each declare their modules, and the root entry declares all of them, so mixing
the root entry with `app` or `shell` in one program declares the same modules twice (TS6200 unless `skipLibCheck` is on).

The `acde:*` modules exist only inside the runtime. Import types only (`import type`, or a `/// <reference types>`
directive): the package has no code to run. Which modules a page may import is set by the capabilities in its manifest.

The declarations resolve under every TypeScript `moduleResolution` (`bundler`, `node16` / `nodenext`, `node10`).

## Contract level

Each version carries the runtime contract level it describes, in `package.json`:

```json
"acde": { "apiLevel": 1, "minApiLevel": 1 }
```

The same numbers are in the files `api-level` and `min-api-level`. A runtime reports its own levels in its `--version`
line; acde compares the two and says when a project's SDK is newer than the runtime it starts.

## License

AGPL-3.0-only. Source: [0x00-Community/libacde](https://github.com/0x00-Community/libacde), directory `acde-api/`.
