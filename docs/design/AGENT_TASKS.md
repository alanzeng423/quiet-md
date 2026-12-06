# 待办指派给 Agent

2026-12-05，第一版已实现（`src/tasks.rs`、`src/editor/tasks.rs`、`crates/cli/src/tasks.rs`）。建在「评论和 Agent」（COMMENTS.md）之上：同一个 Agent 注册表、同一套运行（`agent_runs`）、同一份按字段合并的存储。评论 @Agent 照旧；这里加的是第二个入口：**把一条待办指派给 Agent**，它的运行过程就显示在待办下面。

## 已定（2026-12-05）

- **两个入口都要**：评论里 @Agent（COMMENTS.md），和待办指派（本文）。两者共用运行、注册表、项目目录和会话续接。
- **待办还是待办**：勾选、缩进、拖动、转换、Markdown 导出都不变。指派写在文档旁边（`.quiet/comments/`），不写进文档文件，所以 `.md` 和 `.xml` 都能指派，飞书兼容不受影响。
- **项目目录**：指派时选。默认是笔记库（顶层文件夹的目录）；也可以选任意文件夹，存绝对路径，最近用过的几个记在本机设置里。**不考虑同步到另一台电脑**：别的设备打开时只显示，不在那里运行。
- **改动放哪**：默认直接在所选目录里运行；所选目录是 git 仓库时，指派时可以勾「独立 worktree」，Quiet 为这次任务建一个新分支和 worktree，Agent 在那里改，完成后用户自己合并。
- **权限**：完全权限，和评论一样（Claude Code `bypassPermissions`，Codex `--dangerously-bypass-approvals-and-sandbox`）。笔记的兜底是开始前存的版本；代码的兜底是 git（和可选的 worktree）。

## 用户看到的

### 指派

- 悬停在待办行上，行的右端出现一个淡的「指派给 Agent」按钮（人形）。待办没有文字、文档只读或已经指派过时没有这个按钮。
- 点开是一个弹出框：
  - **Agent**：本机找到的（注册表里命令存在的），按名字单选（分段控件）。默认上次用的。
  - **在哪里运行**：「笔记库」、最近用过的几个文件夹（最多 5 个，不存在的不列）、「选择文件夹…」（系统的文件夹选择框）。
  - **独立 worktree**：所选目录是 git 仓库时才出现，默认关（开关）。
  - **补充说明**：可选；回车开始，Shift+回车换行，Esc 关闭。
  - 「取消」「开始」。
- 任务描述 = 待办的文字 + 它下面的子块（转成 Markdown）+ 补充说明。所以可以在待办下面缩进写详细要求。

### 运行中：待办下面的运行视图

待办那一行不动，它下面、子块上面多出一块，像 Claude Code / Codex 的终端界面那样只显示最近几步：

```
 ◐ Codex · foo-app (quiet/fix-login) · 1:23                 停止
   ⏺ Read src/login.rs
   ⏺ Bash cargo test login
     ⎿ 12 passed
   ⏺ Edit src/login.rs
   ✻ 正在思考…
```

- 第一行：头像、Agent 名、目录名（笔记库显示「笔记库」；worktree 时是仓库名加分支名）、状态和已用时间；右边是动作（运行中：停止；结束后：继续（有会话、Agent 能续接时；在等你回答时是「回答」）、重试（没成功、也不在等你回答时）、✕ 取消指派）。
- 下面最多 5 步，前面还有的写「… 前面还有 N 步」，等宽字体：Agent 说的话取第一行；工具调用是「名字(最能说明它的参数)」，工作目录里的路径写成相对路径；结果取第一行，缩进在 `⎿` 后面，失败的标红。运行中最后一行是「✻ 正在处理…」。
- 点视图展开完整过程（和评论的「执行过程」同一份数据）；再点收起。
- 视图有淡底色、圆角，左边和待办文字对齐；不进撤销栈，在视图里按下不移动光标；拖动待办时它跟着待办走，因为它画在待办的块里。

### 结束后

- 成功（进程退出码 0）：
  - 显示 Agent 的最后一段话（结果总结），去掉 Markdown 的强调和代码标记、列表写成圆点，折叠成 4 行，点开看全部；状态旁是用时和费用（有的话）。
  - **自动勾上这条待办**，只勾一次：用户取消勾选后不会再被勾上。
- **等你回答**：提示词要求 Agent 没有用户的决定就做不下去时（缺信息、几种做法要用户选）不要猜，让最后一段以 `QUESTION:` 开头写出问题后结束（`claude -p`、`codex exec` 都不能在运行中途停下来等人）。退出码 0、最后一段话里有这样一段（允许 Markdown 的 `**`、`>` 包着），运行就标为 `Asking`，不算成功：待办不勾，状态显示「等你回答」（`warning_foreground`），问题去掉标记后完整显示、不折叠，右边是「回答」按钮（不显示重试）。回答和「继续」一样，接着同一个会话跑，新一轮开头是「› 你的回答」；那一轮成功了才勾上待办，还要问就再次进入「等你回答」。Agent 不能续接会话时（没有 `resume_args`）只能重试。`quiet task list` / `read` 的状态是 `asking`，结果就是这个问题。
- 失败、停止、超时：显示原因（和日志最后一行相同时不重复）和「重试」，待办不勾。重试用同一个目录；worktree 任务沿用上次建好的 worktree。
- 「继续」：在视图里打开一个输入框，写下一句，回车后**接着同一个会话**跑（Claude Code `--resume`，Codex `exec resume`），在上次运行的目录里；视图显示新一轮：先是「› 你说的话」，再是这一轮的过程。
- ✕ 取消指派：还在运行的先停下；任务和运行记录标为删除，视图消失，待办本身不动。

### 别处

- 评论面板不列任务（任务只在待办下面显示）。
- 文档没打开时运行照常；回到这篇文档时读进最新状态，成功的任务这时补勾。
- 命令行：`quiet task list DOC`、`quiet task read T`、`quiet task assign DOC#REF --agent ID [--dir D] [--worktree] [--note TEXT]`、`quiet task unassign T`。`assign` 只写下任务和一次排队的运行，本机应用打开这篇文档时启动它；`unassign` 会停下本机还在跑的运行。

## 数据

全部在 `.quiet/comments/<文档 id>/<设备 id>.json`，按字段合并（COMMENTS.md）。新增的字段旧版本读不到也不影响。

- **线程**加 `task`（有它就是任务，没有就是评论）：
  - `agent`：注册表 id。
  - `dir`：绝对路径；空表示笔记库。
  - `worktree`：是否独立 worktree。
  - `note`：补充说明。
  - `checked`：已经替用户勾过的那次运行的 id（只勾一次）。
- 任务的锚点和评论一样，是盖住整条待办文字的 mark（`Marks::comments`）；编辑器里**不画高亮**，而是在含有这个 mark 的待办下面画运行视图。
- **运行**加：
  - `cwd`：实际运行的目录（worktree 时是 worktree 的路径）。
  - `branch`：worktree 的分支名。
  - `session`：Agent 自己的会话 id，从日志里读（Claude `system/init` 的 `session_id`，Codex `thread.started` 的 `thread_id`），用于「继续」。
  - `resume`：这次运行接着哪个会话；`ask`：这一轮用户说的话（「继续」时）。
  - `result`：最后一段话（成功时从日志读出）。

## 运行

在 `agent_runs` 上加：

- **启动参数**：注册表的 `args` 里新增占位符 `{cwd}`、`{library}`；加 `resume_args`（含 `{session}`、`{prompt}`）。Claude Code 加 `--add-dir {library}`，让它在代码仓库里也能读写笔记库。
- **工作目录**：任务的 `dir`；为空时是顶层文件夹的目录（评论也是）。目录不存在时运行直接标「出错：目录不存在」。
- **worktree**：`git -C <dir> worktree add -b quiet/<待办的英文字母和数字，没有就是 task>-<短 id> <本机应用数据>/quiet-md/worktrees/<仓库名>-<短 id>`；所选目录在仓库的子目录时，Agent 在 worktree 里对应的子目录运行。失败（不是 git 仓库、分支已存在）就标「出错」并带上 git 的输出。worktree 不自动删除。
- **成功的判定**：任务不要求 Agent 调用 `quiet comment reply`；进程退出码 0 就算成功，结果取日志里的最后一段话（Claude `result`，Codex 最后一个 `agent_message`）；那段话里有以 `QUESTION:` 开头的一段时是「等你回答」（`comments::question`），不算成功。Agent 若自己回复了，也照常显示。
- **提示词**：告诉它这是一条待办、任务描述、所在文档和位置、工作目录（worktree 时说明分支）；可以用 `quiet` 读写笔记；最后一段话写结果总结（做了什么、改了哪些文件、还有什么要用户处理）；**不要自己勾选这条待办**。
- **显示**：Workspace 每秒检查一次时，把当前文档里每个任务的状态和最近几步（只读日志的末尾）交给编辑器（`TaskLook`，和 `CommentLook` 同一种做法）；运行中的任务每秒刷新一次。
- **退出与重开**：和评论一样，进程不属于应用，应用退出后照常运行，下次打开文档时按 `.exit` 文件和进程号判断。
- **Windows**：见 COMMENTS.md「运行」的 Windows 一条（找命令、npm 的 `.cmd`、不弹控制台窗口、停止整棵进程树）。运行视图把工作目录下的路径写成相对路径时，`\` 和 `/` 都认，也认 Git Bash 的写法（`/c/Users/…`），盘符不分大小写（`c:\Users` 就是 `C:\Users`）；提示词里待办下面的说明最多 6000 字、补充说明 4000 字，整条命令行不超过 Windows 的 32 767 个字符。

## 分阶段

1. 评论和 Agent 移植到最新 main（COMMENTS.md 原样），检查全部通过。——完成
2. 共用的部分：项目目录（含最近用过的）、会话续接、成功时读出结果、`{cwd}` / `{library}` / `resume_args`。——完成
3. 待办指派：弹出框、运行视图、自动勾选、继续 / 重试 / 停止，飞书主题下也要有。——完成
4. worktree；各语言的文案；`quiet task` 命令；文档。——完成；开始指南还没写这一节。

## 测试

- `QUIET_AGENT_CLAUDE` 指向一个假的 Agent（按 Claude Code 的 `stream-json` 写日志），UI 脚本就能走完指派、运行、成功勾选、失败重试、停止、继续、取消指派、worktree，不花真的额度。
- Windows：`agent_runs` 的单元测试拿 npm、pnpm、Yarn 生成的 `.cmd` 检查启动的是哪个程序、提示词的换行还在；运行视图的测试检查 `\` 路径和盘符大小写。CI 的 Windows 任务（每晚、PR、手动的 `gh workflow run ci.yml`）在真的 Windows 上跑这些测试和 `quiet task` 的命令行测试；推送到 main 的快速任务只做 Windows cfg 的 clippy。
- 脚本用 `anchor` 点这些控件：`task-assign:<待办的第一个词>`、`task-start`、`assign-worktree`、`task-stop:…`、`task-retry:…`、`task-follow:…`、`task-unassign:…`；「选择文件夹…」用 `pick` 加 `row Choose Folder…`。

## 第一版不做

- 块菜单里的「指派给 Agent…」；视图的「⋯」菜单（复制工作目录路径、在访达中显示 worktree）。
- 同步到另一台电脑后在那里运行。
- 一条待办同时指派给多个 Agent。
- 任务看板（按状态列出所有任务）。
- worktree 的合并、清理界面。
