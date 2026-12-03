# DOM 包装对象的生命期 (acde-dom `realm.ts`)

结论: 一棵树上的包装对象同生同死. 树连在文档上时一直活着; 不在文档上时, 页面拿着这棵树里任何一个节点 (的包装对象),
整棵树的包装对象 (连同它们上面的监听器、expando、在 WeakMap 里的身份) 就都活着; 谁都不拿了, 整棵树一起被回收, 原生节点随后释放.
这和 Chromium 经 wrapper tracing 得到的语义一样: 节点经父子关系可达, 它的包装对象就可达.

- **为什么**: 原来不在文档上的包装对象一律只有 WeakRef. 页面在一棵断开的子树里给内层节点挂了监听器, 只拿着外层 (或什么都不拿, 之后从
  别处再找回来), GC 就可能收走内层的包装对象, 监听器和 expando 跟着丢; 之后再取这个节点得到的是新的空包装. Obsidian 1.15.1 的「Create local
  vault」面板就是这样: 面板在文档外搭好, 按钮不留引用, 之后才挂上, 点「Create」「Back」都没反应.
- **树**: 和原生回收的单位一样, 按 `tree_root` 分 (`src/render` `Engine::tree_root`: 顺着父节点往上, 到了 `<template>` 的内容片段就接着走到
  那个 template). 所以 template 的内容和 template 同一棵树; 连着的 template 的内容属于文档这棵树, 虽然它们 `isConnected` 是 false.
  原生接口 `describe` 的第五项是节点的树根, `treeRoots(ids)` 一次给一批节点的树根 (节点已释放给 `NONE`).
- **分组**: 包装对象的 `[GROUP]` 指它所在的树: 文档这棵树是常驻的 `DOCUMENT_GROUP`, 它的包装对象放在 `strong` 表 (强引用);
  别的树各有一个 `Group {root, members}`, `members` 强引用这棵树的全部包装对象, 每个包装对象又经 `[GROUP]` 强引用这个 `Group`.
  于是任何一个成员可达, 整组可达; 整组都不可达时是一个环, GC 一起收走. 包装对象被回收时照旧 `unpin`, 一棵树的钉都没了, 原生在下次
  `commit` 释放整棵树. 按 id 找包装对象用 `weak` 表 (WeakRef; 进过文档的包装对象留着这一项, 再断开时不用重建 WeakRef).
- **按树根找组**: 根有包装对象时就是它的 `[GROUP]` (根的包装对象一定在自己树的组里). 根没有包装对象时 (原生建的树里先拿到了里面的节点,
  或移除的子节点自己没被包装) 组登记在 `orphans` 表 (WeakRef), 根后来有了包装对象就把它收进组、删掉这一项; 表长到上次清理后的两倍时
  扫掉已回收或已换根的项. 常见情形 (根有包装对象) 不分配 WeakRef, 也不登记 `FinalizationRegistry`.
- **独自的根不建组**: 树里只有根自己有包装对象时 `[GROUP]` 是 null (新建的节点都是这样), 不分配组. 不变量: 不是根的包装对象一定在组里;
  组的 `root` 是这棵树的根; 根的包装对象要么在这个组里, 要么 (树里没有别的包装对象时) `[GROUP]` 是 null. 第二个包装对象进来时才建组,
  把根的包装对象收进去.
- **树变了时** (`node.ts` 的 `insert` / `remove` / `replaceAll`, `page.ts` 的 `loadPage`), 在原生改完之后调 `realm.ts`:
  - `joined(parent, node)`: node 原来是根 (`[GROUP]` 为 null, 或组的 root 就是它) 时整组并进 parent 的组, 小的并进大的
    (parent 是独自的根时直接把 node 的组的根改成 parent), 不走子树; 原来在别的树里时用 `pinnedIn(node)` 只搬这棵子树里的.
  - `emptiedInto(parent, fragment)`: 片段的子节点搬走、片段留下: 片段的组整个并过去再把片段自己拿出来; template 的内容片段
    (组的根不是它) 用插入前取的 `pinnedIn` 逐个搬.
  - `separated(root)`: 移除后 root 自成一棵树: 把子树里的包装对象搬进新组 (组里只有它自己时直接变成独自的根).
  - `rehome(ids)`: 通用的重新归组, 用 `treeRoots` 问原生每个节点现在的树根. `replaceAll` (`textContent`、`innerHTML`、`replaceChildren`)
    用原生 `replaceChildren` / `setTextContent` 的返回值: 被换掉的子节点的子树里有钉 (包装对象) 的节点, 原生在同一次调用里给出
    (每个换掉的子节点各自成树, 连着的父节点下的还要 `disconnect`); 没有就什么都不做. `loadPage` 对旧文档的包装对象用它.
  - 连接状态 (`[CONNECTED]` 和 `lifecycle` 钩子) 与分组分开: `connect` / `disconnect` 只改标志、按树序调钩子 (自定义元素的回调靠这个顺序),
    仍由 `pinnedIn` 的结果给出.
- **ShadowRoot** 是摊平的: 它和宿主同一个 id, `[CONNECTED]`、`[GROUP]` 都读宿主的; `joined` / `emptiedInto` 经它的 `[HOLDER]` 换成宿主的包装对象再操作.
  影子根的孩子因此就是宿主元素的孩子, 和宿主自己的 (light) 孩子排在一起; 经影子根插进来的 (`insert`、`replaceAll`、`innerHTML`) 由 `markShadowChildren`
  逐个调原生 `setShadowChild` 标上 (blitz `NodeFlags::IS_SHADOW_CHILD`, 离开父节点时清掉), 样式靠它分树: 影子树里的 `<style>` 只管这棵树和宿主
  (`:host`、`::slotted()`), 文档的规则进不去 (acss `docs/cascade.md`「Shadow DOM」). 排版仍按原生的孩子顺序, 没有 slot 的分配.
- **活集合** (`liveCollection` 建的 `HTMLCollection`、`NodeList`、`RadioNodeList` …) 强引用建它的节点 (`[OWNER]`, 第一个参数), 它的源函数
  只记 id: 页面只拿着集合时, 那棵树照样活着, 集合不会读到已释放的节点 (WPT `dom/collections/HTMLCollection-detached-root-gc.html`).
- **代价**: 新建节点插进连着的父节点不建组, 也省掉了原来每次插入的 `pinnedIn` (`test/lifetime.test.ts`「fresh nodes appended where
  they belong cost no subtree walks」); 在文档外一层层搭树时每次插入是常数时间 (并组按大小). 从一棵断开的树中间搬走或移除子树时走那棵子树;
  `textContent` / `innerHTML` 只在原生里走被换掉的子树 (原来连着的父节点要在前后各走一遍整棵子树).
- **测试**: `js/dom/test/lifetime.test.ts` (监听器、expando、WeakMap 身份在 GC 后还在; 没人拿的树被回收、原生节点释放; 1500 步随机变动后
  每个包装对象的组和原生的树根一致). 测试的 mock (`test/mock/tree.ts`) 同样按跨 template 的树根回收, 也照规范拒绝把 template 插进自己的内容.
  原生一侧的 `describe` / `treeRoots` 在 `tests/render/dom/tree.rs`.
