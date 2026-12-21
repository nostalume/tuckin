# tuckin

本文介绍 Tuckin 0.3.0 的使用方法。

[English](README.md)

用一个仓库管理多台机器的 dotfiles。你可以部署整份配置，也可以只接管应用配置里的几行，并把敏感值加密后放进仓库。

已安装发行版请参考对应标签下的 README。

[安装](#install) · [部署第一个文件](#first) · [跨平台路径](#repository) · [标签](#templates) · [补丁](#patch) · [密封](#seals) · [脚本](#scripts) · [操作指南](docs/operations.zh-CN.md)

<a id="install"></a>

## 安装

发行包支持 Windows x64、Linux x64 和 Apple Silicon macOS。[下载 v0.3.0](https://github.com/nostalume/tuckin/releases/tag/v0.3.0) · [从源码构建](#build)

**Windows 上的 Scoop**

安装 Git 后，把 Tuckin 仓库添加为 Scoop bucket，再从中安装。

```powershell
scoop bucket add tuckin https://github.com/nostalume/tuckin
scoop install tuckin/tuckin
tuckin --version
```

升级时先运行 `scoop update`，再运行 `scoop update tuckin`。每次发布新版后，Release 工作流会更新仓库里的 [Scoop manifest](tuckin.json)。

**Linux 或 macOS 上的 Nix**

Nix 默认安装校验和固定的 GitHub 发行二进制。发布完成后，Release 工作流会从同一次发行更新其[版本与校验和](.github/release.json)，与 Scoop manifest 保持一致。

```sh
nix --extra-experimental-features 'nix-command flakes' profile add github:nostalume/tuckin
tuckin --version
```

用 `#source` 从所选版本的源码构建。

```sh
nix --extra-experimental-features 'nix-command flakes' profile add 'github:nostalume/tuckin#source'
```

**安装脚本**

在脚本所在目录运行对应平台的命令。脚本会校验发行包，默认将程序安装到 `~/.local/bin`。[发行版 PowerShell 脚本](https://github.com/nostalume/tuckin/releases/download/v0.3.0/install.ps1) · [发行版 shell 脚本](https://github.com/nostalume/tuckin/releases/download/v0.3.0/install.sh)

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 v0.3.0
```

PowerShell 脚本会把默认安装目录加入用户 PATH。重新打开终端后运行 `tuckin --version`。也可用 `& "$HOME\.local\bin\tuckin.exe" --version` 直接确认。

```sh
sh install.sh v0.3.0
export PATH="$HOME/.local/bin:$PATH"
tuckin --version
```

如果每次启动 shell 都需要这行 `export`，把它写入 shell 实际读取的启动文件，例如交互式非登录 Bash 的 `~/.bashrc` 或交互式 Zsh 的 `~/.zshrc`。当前源码中的 shell 脚本会为所选目录输出可直接执行的命令，启动文件由你管理。

可以通过 `TUCKIN_INSTALL_DIR` 选择其他安装目录，例如一个已在 PATH 里的目录。Windows 安装脚本在使用自选目录时由调用者管理 PATH。

<a id="first"></a>

## 部署第一个文件

找一个新建的空目录作为练习仓库，并为练习选择主目录里尚未使用的文件名。运行 `tuckin init`，再在仓库里新建 `home/.tuckin-demo`，写入两行。

```ini
theme=light
zoom=125
```

以下命令在仓库目录运行。

```text
tuckin diff --patch home/.tuckin-demo
tuckin apply --no-scripts home/.tuckin-demo
tuckin diff
```

第一次预览显示 `create`，退出码 1 表示还有待写项。打开 `~/.tuckin-demo`，可以看到刚写的两行。最后一次预览输出为空，退出码为 0。主目录里的其他文件留在原处。

已有仓库时，进入其目录后从 `tuckin diff` 开始。普通 `tuckin init` 在空目录创建骨架，无需 Git。要克隆信任的仓库，先确保 Git 可用，再在空目录运行 `tuckin init --from <repository>`。如果手头只有仓库归档，解包后在里面运行 `tuckin status`。

<a id="repository"></a>

## 让同一份配置落到各平台的正确位置

假设你把 Zed 的设置放在 `home/@config/zed/settings.json`。在 `tuckin.toml` 添加以下映射，让同一份源在各个平台找到 Zed 的配置目录。

```toml
[map.home]
win = "dirs:home"
posix = "dirs:home"

[map."home/@config/zed"]
win = "dirs:config/Zed"
linux = "dirs:config/zed"
posix = ".config/zed"
```

Windows 上的 `dirs:config/Zed` 从系统配置目录开始。使用后备值的 POSIX 系统上，`.config/zed` 从上一级映射开始，这里就是主目录。运行命令时仍使用同一个源路径。

<a id="templates"></a>

## 给两台机器分配不同角色

假设工作站和一台 Linux 服务器共用仓库。服务器上，在 `tuckin.toml` 旁建一个 `tuckin.tags`，单独一行写 `headless`。把 `/tuckin.tags` 加入 Git 忽略文件，让机器各自选择角色。使用上一节的映射，再向 `tuckin.toml` 添加这条规则。

```toml
[[ignore]]
platform = "linux"
tags = ["headless"]
paths = ["home/@config/zed/**"]
```

在服务器上运行 `tuckin status`，计划里就没有 Zed。未启用该标签的 Linux 工作站仍会管理它。标签也可以选择模板值。例如在源里写 `editor={{editor}}`，在 `[data]` 配置 `editor = "vi"`，再在 `[data."@headless"]` 配置 `editor = "nano"`。

<a id="patch"></a>

## 只管理应用配置里的一行

回到第一个练习。假设应用要自己保存缩放值，而你只想控制主题。保留主目录里的目标，把仓库的 `home/.tuckin-demo` 换成这一行。

```handlebars
{{#patch prefix="theme="}}dark{{/patch}}
```

运行 `tuckin diff --patch home/.tuckin-demo`。从整文件改为补丁会引入一个新管理范围，用 `tuckin apply --no-scripts --overwrite home/.tuckin-demo` 确认这次更新。目标里会出现 `theme=dark`，旁边仍是原来的 `zoom=125`。以后应用修改缩放，再次部署也只管理主题值。如果目标已有稳定的 `zoom=` 行，而主题行可能还没出现，可以在补丁头部加 `insert_before="zoom="`。管理多行时可用[两个标记之间的补丁](docs/spec.zh-CN.md#patch)。

## 保存全文件，同时只管理几个设置

软件会改变其他设置，但换机器时你可能仍希望恢复完整配置。保留上面的补丁，然后执行：

```text
tuckin absorb --whole home/.tuckin-demo
```

Tuckin 将声明周围的目标文本保存在 `{{#record}}…{{/record}}` 内。已有目标仍只应用 theme 补丁；目标缺失时才使用完整副本恢复。以后普通 `tuckin absorb home/.tuckin-demo` 同时刷新上下文和声明值；apply 不刷新保存的副本。

如果文件里有其他程序使用的 `{{ home }}`，在完整文档的声明之间原样写即可。在补丁值或普通模板里，要写成 `\{{ home }}` 才能保留原文。

只希望回收而不向运行中的软件强制写入某个值时，将定位片段写为 `record`。两种角色均可引用共享值或使用本地密封。完整回收前先填好全部敏感片段；未声明文本按普通文本保存。参见[完整记录操作](docs/operations.zh-CN.md#complete)。

<a id="seals"></a>

## 保存与共享秘密

在 `~/.tuckin-demo-token` 创建另一个测试文件，写入 `demo-value` 这样的假令牌。以下命令在练习仓库运行。

```text
tuckin init --key
tuckin add --encrypt home/.tuckin-demo-token
tuckin diff --patch home/.tuckin-demo-token
tuckin apply --no-scripts home/.tuckin-demo-token
```

仓库里现在用 `seal` 块保存密文。Add 负责收录，apply 也会保护部署副本的访问权限。Tuckin 创建或复用本地私有身份，首次设置时把公钥收件人写入 `tuckin.toml`。私钥及其备份留在仓库外，无需外部加密程序。可以用顶层 `identity_file = "~/.config/age/keys.txt"` 显式指定位置。收件人是公钥，可以提交到 Git。

例如在 PowerShell 中设置 `$env:EDITOR = 'code --wait'`，或在 POSIX shell 中设置 `export EDITOR='zed --wait'`。可执行路径含空格时，先给路径加引号，再追加参数。

要编辑整文件秘密，用 `EDITOR` 指定可信且会等待文件关闭的编辑器，运行 `tuckin edit home/.tuckin-demo-token`。Tuckin 使用私有临时目录，Windows 上须位于本机 NTFS。无需编辑器的一行输入可用 `tuckin edit home/.tuckin-demo-token --seal`。

### 一份密码，两个消费者

将共享密码放在一个定义中，把 `sync_password` 加入练习仓库已有的 `[data]` 表；没有该表时按下面创建：

```toml
[data]
sync_password = { seal = "" }
```

在 `~/.tuckin-demo-client.toml` 创建测试目标，内容为 `theme = "light"`。在仓库内创建 `home/.tuckin-demo-client.toml`，写入以下补丁。密码行缺失时插在主题前，之后再运行则更新该行。

```handlebars
{{#patch name="password" prefix="password =" insert_before="theme ="}} {{quote sync_password}}{{/patch}}
```

再创建源文件 `home/.tuckin-demo-password`，只放一个引用：

```handlebars
{{sync_password}}
```

现在只填一次密码。在隐藏输入提示中输入 `demo-value` 这样的假值。

```text
tuckin edit home/.tuckin-demo-client.toml --seal=password
tuckin diff
tuckin apply --no-scripts home/.tuckin-demo-client.toml home/.tuckin-demo-password
```

编辑回执指向 `tuckin.toml` 的 `data.sync_password`：`password` 选中补丁，再沿引用找到定义。TOML 目标获得 `password = "demo-value"`，主题保留；第二个目标获得原始值。`quote` 负责 JSON/TOML 字符串需要的引号和转义。源里的换行仍是字面内容，因此第二份源若带末尾换行，目标也会带上。两个目标都按私有文件发布，预览隐藏内容。

共享用户名也用相同方式，可以是普通字符串或另一个加密定义。备份仓库自己的独立加密密码使用不同的数据键。共享由显式引用建立，不按密码文本相等推断。 [组合操作案例](docs/operations.zh-CN.md#composed)进一步介绍独立连接、重复字段的范围定位和应用配置完整记录。全局定义区分对象与用途，文件内名称可以保持为 `username`、`password`。

### 收回本机修改

把测试客户端目标里的密码行改成 `password = "new-demo-value"`，然后运行：

```text
tuckin absorb home/.tuckin-demo-client.toml
tuckin diff
tuckin apply --no-scripts home/.tuckin-demo-password
```

Absorb 更新加密定义并保留补丁引用。另一个目标要等 apply 才改变；重复 absorb 不会用那份未修改的旧副本覆盖新值。若两个消费者分别改成不同密码，absorb 在写源之前停止。可用 `tuckin absorb home/.tuckin-demo-client.toml --seal=password` 显式选择可信副本，再部署其他消费者。没有部署记录时，也可这样选择，或直接编辑定义：

```text
tuckin edit tuckin.toml --seal=sync_password
```

### 换钥或恢复值

`tuckin edit --rekey` 保持明文，为工作树中的全部原生密文重新加密，包括被忽略的来源和未激活数据层。正常轮换保留旧身份，先加密给新旧两个收件人，再切换新身份并仅加密给新收件人。退役旧钥前，按[两阶段轮换流程](docs/spec.zh-CN.md#rotation)完成操作。

若旧身份已丢失但仍有可信部署副本，配置新收件人后运行 `tuckin absorb home/.tuckin-demo-client.toml --seal=password --rekey`。它以当前目标为新值，不打开旧密文。`absorb --rekey` 也可恢复多份选中目标，但同一定义的输入必须一致；没有可读副本的秘密无法恢复。[规范](docs/spec.zh-CN.md#seals)定义了选择范围、空值与失败效果。

<a id="scripts"></a>

## 部署后运行初始化

在信任的仓库中，可以把初始化脚本放到 `scripts/`，例如用 PowerShell 7 运行的 `scripts/gate-10-setup.ps1`。`tuckin apply` 先写文件，再运行初始化脚本。以 `gate-` 开头的脚本成功后可在后续部署中复用结果。只想部署文件时，运行 `tuckin apply --no-scripts`。

部署前先安装脚本的运行时：`.ps1` 需要 `pwsh`（PowerShell 7），`.sh` 需要 `sh`，`.py` 需要 Python 3，`.lua` 需要 Lua。必需运行时缺失会在写文件前停止操作。完整选择规则见[解释器派发](docs/spec.zh-CN.md#scripts)。

<a id="cli"></a>
<a id="deployment"></a>

## 命令与参考

如果 `apply` 提示会覆盖已有改动，先用 `tuckin diff --patch home/.gitconfig` 看差异。想保留本机改动，可以对支持回收的源运行 `tuckin absorb home/.gitconfig`。确定采用仓库版本时，运行 `tuckin apply --overwrite home/.gitconfig`。普通 `apply` 只列出少量已写入的路径。需要完整清单时加 `--list`，想看本次实际写入的单文件片段时加 `--patch home/.gitconfig`。

用 `tuckin --help` 找命令，用 `tuckin apply --help` 查具体用法。`status` 列出计划，`diff` 查看待改项，`apply` 执行部署。`add` 将已有文件收进仓库，`edit` 用 `EDITOR` 指定的程序与参数打开源，`absorb` 将受支持的目标改动收回源。

[已有文件操作指南](docs/operations.zh-CN.md)：选择保留哪份内容、回收本机修改、插入设置、共享私密值，以及恢复文件或密钥。

[行为规范](docs/spec.zh-CN.md) · [架构](docs/architecture.zh-CN.md)

<a id="build"></a>

## 从源码构建

使用 Rust 1.88 或更新版本运行 `cargo build --release --locked`。可执行文件在 `target/release/tuckin`，Windows 上为 `target/release/tuckin.exe`。
