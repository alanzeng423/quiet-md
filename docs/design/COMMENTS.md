# 评论和 Agent

第一版：2026-11-30。方案见 `~/agent-jobs/comments-agent-plan.md`，用户的决定见下面的「已定」。

## 用户看到的

- 选中正文里的文字，点浮动工具栏最右边的「评论」（⌘⌥M），右边打开「评论」面板（和「版本历史」同一个位置，两者互斥），新评论框已经聚焦。文字立刻标上浅黄色；取消就去掉。
- 回车发送，⇧回车换行。输入 `@` 弹出本机找到的 Agent，上下键选，回车或 Tab 填进 `@Claude Code `。评论里每个 `@名字` 都会让对应的 Agent 处理这条评论。
- 面板按正文顺序列出线程，「未解决 / 已解决」两个标签。卡片顶部是引用的原文（原文删掉了就显示「原文已删除：…」，线程留着）。悬停卡片出现「解决」和「删除」；已解决的显示「重新打开」。解决、删除都有「撤销」。回复已解决的线程会重新打开它。
- 点正文里的高亮打开对应线程；点卡片滚到正文那里。当前线程的高亮颜色更深。
- Agent 处理中：头像、名字、转圈和已用时间。悬停出现「停止」。结束了却没回复（或出错、停止、超时）时显示原因和「重试」。
- Agent 的回复按 Markdown 显示，作者是它的名字和头像。旁边有一个很淡的「执行过程」图标，点开是它说的话和每次工具调用（可逐个展开看输入输出），最后是用时和费用。
- 第一次 @ 某个 Agent 时，面板顶部说明一次：它在这台电脑上运行，用你的账户额度，权限和你一样，对文档的改动会留下版本、可以在版本历史里撤销。点「知道了」收起，以后不再说明。
- 文档「…」菜单里有「评论」，带未解决的数量。

## 已定（2026-11-30）

- **权限**：Agent 的权限和用户一样，不限工具。兜底不靠白名单，靠可撤销：每次运行前先保存文档并强制存一个版本，标签写「Claude Code 开始前」；评论的删除都是软删除，可以恢复。
- **存储**：`.quiet/comments/<文档 id>/<设备 id>.json`，不改 `store::FORMAT`（旧版本不读这个目录）。
- **正文**：Markdown。对齐飞书评论能显示的格式：粗体、斜体、删除线、行内代码、链接、@ 提及、列表、引用、代码块；图片显示成链接（第一版不内嵌）。标题、表格、分割线也能显示，但不鼓励。
- **超时和并发**：默认都不限。`agent_runs::Local` 里有 `run_timeout`（秒）和 `max_runs`，设置界面不开放。
- **作者**：Agent 用自己的名字和头像，用户自己显示「我」。Agent 来自注册表（见下），以后可以让用户添加。

## 数据

`crates/core/src/comments.rs`（`fdl_core::store::comments`）。

- 每台设备只写自己的文件，读的时候合并。每个字段是 `[值, 时间戳]`，时间戳是混合逻辑时钟，和 `meta.rs` 一样，后写的生效。所以两台设备同时回复、同时解决都不会冲突。
- 三种对象：线程（`t-…`：锚点、resolved、deleted、created）、评论（`c-…`：线程、作者、正文、时间、deleted、由哪次运行写的）、运行（`r-…`：Agent、线程、触发它的评论、设备、开始时间、状态、结束时间、说明、进程号）。
- **锚点**：引用的文字（按块分段）、前后各 24 个字符、块引用（`#3.1~k7f2`）、同一文字在块里第几次出现、起始字符位置、`detached`。重新定位时先找块引用指向的块，取离原位置最近的一处；块找不到，就在全文里找这段文字，取前后文对上最多的一处；文字哪里都没有了就标 `detached`。跨几个块的引用，后面几段要在紧接着的块开头找到。
- **编辑时的锚点**：打开文档时，每个线程变成文字上的一个 mark（`Marks::comments`），随着编辑一起移动、拆分、合并，打字时不会延伸（`typing_marks` 清掉它）。写文件的地方（DocxXML、Markdown、HTML、剪贴板）都先 `RichText::visible()` 去掉这个 mark，所以文档文件里永远没有评论。每次保存后 `reconcile` 把 mark 的当前位置写回锚点（有变化才写）。撤销把 mark 撤掉的话，`reconcile` 会按存下的锚点重新挂上。
- `editor::Core::add_comment` / `drop_comment` 不进撤销栈：评论不是文档内容。

## 运行

`src/agent_runs.rs`。

- 提交评论时，每个 @ 到的 Agent 生成一条 `Queued` 的运行。启动前先 flush、存版本，然后在顶层文件夹目录下启动 Agent 的命令行（独立进程组，stdout/stderr 写进本机日志 `quiet-md/agent-runs/<run>.jsonl`（本机应用数据目录；测试时在临时目录），由一个线程等它结束并写 `<run>.exit`）。环境变量 `QUIET_COMMENT_RUN=<run>`。
- 提示词告诉 Agent：这条评论在哪篇文档、引用了什么、线程里已有什么；用 `quiet` 读写文档；做完用 `quiet comment reply <线程> --text '…'` 回复**一次**，只写结果，不写过程。提示词作为一个参数交给 Agent，要放得进 Windows 一条命令行（32 767 个字符）：被评论的原文最多 2000 字，每条消息最多 4000 字，线程合计超过 12 000 字时只带最近的几条（完整的用 `quiet comment read` 看）。
- `quiet comment reply` 看到 `QUIET_COMMENT_RUN` 时，以这次运行的 Agent 署名，并把运行标为 `Done`；同一次运行再回复会被拒绝。
- 应用每秒检查一次：评论目录变了就重新读（Agent 的回复、另一台设备的评论）；本机的运行进程结束了却还是 `Running`，退出码 0 记为「没有回复」，非 0 记为「出错」并带上日志最后一行。
- 应用退出后 Agent 照常运行；下次打开文档时，按进程号和 `.exit` 文件判断它是否还在运行。
- **找命令**：先在应用的 PATH 里找，再找 Agent 安装器和 Node 包管理器常放的目录（从访达 / 资源管理器打开的应用，PATH 可能不全）。Windows 上同一目录里先找 `.exe` 再找 `.cmd`、`.bat`；那些目录是 `%USERPROFILE%\.local\bin`（Claude Code 自己的安装器）、`%APPDATA%\npm`、pnpm、Volta、Yarn、Bun、Scoop、mise、WinGet 的目录，`NVM_SYMLINK`、`%ProgramFiles%\nodejs` 和 Chocolatey。应用自己的目录排在最前面，Agent 用的 `quiet` 就是同一个版本（Windows 安装包把 `quiet.exe` 放在 `quiet_md.exe` 旁边）。
- **Windows**：`.cmd` / `.bat` 只能经 cmd.exe 启动，而 cmd.exe 的参数里不能有换行（Rust 直接拒绝），`^ & ! %` 也各有含义；提示词全都有。所以 npm、pnpm、Yarn 生成的 `.cmd`（`npm i -g` 装的 Claude Code、Codex 就是这种）不经 cmd.exe，直接启动它要运行的东西：读出 `.cmd` 里引号中的 `%dp0%\…\cli.js`（pnpm、Yarn 写作 `%~dp0`），用它旁边的 `node.exe`（没有就用 PATH 里的）运行这个脚本；指向 `.exe` 的就直接运行那个程序；Yarn 的只是再调用一个 `.cmd`，就接着读那一个。认不出的批处理文件照常启动，参数里的换行换成空格。启动时用新的进程组、不开控制台窗口（`CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`）；应用里调用的 `git`、`tasklist`、`taskkill` 也都不开窗口（`agent_runs::hidden`）。「停止」用 `taskkill /T /F` 结束整棵进程树（Node、它开的 shell）。进程是否还在用 `tasklist /FO CSV` 按进程号精确比对，和系统语言无关。日志按 UTF-8 宽松地读：控制台程序可能用系统代码页写错误信息，不能让一个字节弄坏整个执行过程。
- 「执行过程」从本机日志解析：Claude Code 的 `stream-json`、Codex 的 `--json` 事件，其他的逐行显示。别的设备上的运行只显示「过程记录在运行它的那台电脑上」。

## Agent 注册表

`comments::builtin()`，再合并本机 `quiet-md/agents.json`（同 id 覆盖，新 id 追加）。每项：id、名字、命令、参数（整个参数是 `{prompt}` 的填提示词；`{library}`、`{cwd}` 填笔记库和运行目录）、接着一个会话的参数（`resume_args`，另有 `{session}`；空的不能「继续」）、输出格式、头像字母和颜色（以后可以换成图片）、是否实测过。待办指派（AGENT_TASKS.md）和评论共用这张表和这套运行。

| id | 名字 | 命令 | 状态 |
|---|---|---|---|
| `claude` | Claude Code | `claude -p {prompt} --output-format stream-json --verbose --permission-mode bypassPermissions --add-dir {library}`；继续加 `--resume {session}` | 已实测 |
| `codex` | Codex | `codex exec --json --skip-git-repo-check --dangerously-bypass-approvals-and-sandbox {prompt}`；继续是 `codex exec resume … {session} {prompt}` | 未实测，选择器里标「实验性」 |
| `pi` | Pi | `pi --mode json -p {prompt}` | 未实测 |
| `deepseek` | DeepSeek Harness | 未知 | 没有命令，不会出现在选择器里 |

`QUIET_AGENT_<ID>`（例如 `QUIET_AGENT_CLAUDE`）可以指向另一个可执行文件，测试时用来换成假的 Agent。

## CLI

```
quiet comment list DOC [--resolved|--all]   线程：id、状态、位置、引用、最后一条
quiet comment read t-…                      一个线程的全部评论
quiet comment reply t-… --text '…'          回复（--text - 从标准输入读）；--as NAME 指定署名
quiet comment resolve t-… [--reopen]
quiet comment delete|restore t-…|c-…        软删除和恢复
```

## 第一版没做的

- 评论正文里的图片只显示成「[图片] 文件名」，不内嵌。
- 表格单元格里的文字能评论，但单元格选区的浮动工具栏上还没有「评论」按钮（用 ⌘⌥M）。
- 脚本 API（`quiet run`）里没有评论操作。
- 自定义 Agent 只能手写 `agents.json`，没有设置界面；头像只有字母和颜色。
