# 处理已有文件

[English](operations.md) · [入门教程](../README.zh-CN.md) · [行为规范](spec.zh-CN.md)

本指南对应 Tuckin 0.3.0。命令从 dotfiles 仓库运行，参数使用仓库源路径：`home/.config/demo/client.toml` 通常部署到 `~/.config/demo/client.toml`。平台映射可以改变实际位置，命令路径不变。

仓库保存你希望保留的内容。`apply` 把它写到本机，`absorb` 把本机修改收回仓库。编辑源文件或收集一个值都不会立即部署。以下使用演示文件和假数据。

## 开始管理一个文件

先决定接管多少内容：

| 需要 | 方法 |
| --- | --- |
| 原样保存整个文件 | `tuckin add home/.config/demo/client.toml` 从已有目标创建源。 |
| 保存整个私密文件 | `tuckin add --encrypt home/.config/demo/private.txt` 创建加密源。 |
| 只保存应用配置中的几个设置 | 为这些设置编写补丁源，其余内容继续由应用维护。 |

`add` 要求目标已存在、源尚不存在。源已建立后，用 `absorb` 回收后续修改。纯片段源需要已有目标和所需标记；完整 record 可恢复缺失配置。

创建密文前先配置收件人。没有旧秘密的新仓库可以运行 `tuckin init --key`：创建或复用私有身份，并在尚无收件人时绑定其公钥。恢复已有加密仓库时，应恢复原来的身份，新钥不能解开旧密文。私有身份及其备份放在 Git 外；详见[身份设置](spec.zh-CN.md#seals)。

## 发现差异时如何选择

先查看选中的文件：

```text
tuckin status home/.config/demo/client.toml
tuckin diff --patch home/.config/demo/client.toml
```

Diff 有待处理差异时退出码为 1，无差异为 0，执行出错为 2。私密预览隐藏内容。

如果实际文件中的修改是你想保留的：

```text
tuckin absorb home/.config/demo/client.toml
```

如果源文件中的修改是你想部署的：

```text
tuckin apply --no-scripts home/.config/demo/client.toml
```

普通 apply 会保护尚未回收的本机修改。审阅后明确决定用源替换它们时，指定精确文件：

```text
tuckin apply --no-scripts --overwrite home/.config/demo/client.toml
```

首次接管不同的文件或补丁范围时，也可能需要这项选择。不要把 `--overwrite` 当作日常选项。`--no-scripts` 跳过初始化脚本，只选择文件不会跳过脚本。Apply 不重启应用，也不删除无关文件。

部署后重复同一批 apply，应无进一步写入；diff 应以 0 退出。需要全部已完成路径时用 `apply --list`；需要单文件的有限差异片段时用 `apply --patch PATH`。选择一种输出方式即可。

## 字段不存在时也能设置

行补丁修改前缀之后的文本。字段可能缺失时，再指定插入锚点：

```handlebars
{{#patch prefix='"font_size":' insert_before='"theme":'}} 15,{{/patch}}
```

这会在唯一的 theme 行前插入缺失的字号行，以后则更新它。多个补丁可以使用同一锚点，缺失行按源顺序插入。缩进和行尾从锚点继承，不必写进前缀。

此例要求目标是 JSON 对象，插入行后面还有成员。逗号由你提供，Tuckin 不解析或修复 JSON。参数外层使用单引号，就不用转义键名中的双引号。

前缀重复时，需要限定范围。用行边界限定搜索范围，不必写入缩进和行尾：

```handlebars
{{#patch prefix="enabled =" after_line="[terminal]" before_line="[editor]"}} true{{/patch}}
```

它修改 terminal 设置，保留同前缀的 editor 设置。行边界忽略前导空格和制表符，并处理 LF、CRLF。标记缺失或不唯一时操作停止，`--overwrite` 不能修复它们。需要精确文本位置（包括行内位置）时，使用 `after` 和 `before`。[补丁规范](spec.zh-CN.md#patch)说明精确匹配规则。

只有明确接管整个区间时，才使用多行 `range` 正文；区间内以后增加的字段也会被替换。相邻字段仍应由应用维护时，保留逐行补丁。

```handlebars
{{#patch after_line="[managed]" before_line="[local]"}}
theme = "dark"
zoom = 125
{{/patch}}
```

标记行保留，中间内容全部替换。`before_line` 前要保留正文末尾的换行。正文使用你写下的缩进和行尾。

修改定位会改变接管范围。目标已匹配时，普通 apply 可确认新范围；否则先比较，再选择保留哪份内容。给补丁改名不会改变其范围和基线。

<a id="complete"></a>

## 保存完整上下文，同时保留软件修改

需要分别决定保存什么用于恢复，以及在已有文件中修改什么。完整 record 保存全文件，内部 patch 决定写入范围，无需把所有字段都写成补丁。

先为需要强制应用的设置编写 patch。保存其余文本前，将敏感值声明为有名称的本地密封或共享引用。由软件提供、只回收而不强制写入的私密值使用 record：

```handlebars
{{#record name="auth" prefix='"token":'}}{{#seal}}{{/seal}}{{/record}}
{{#patch prefix='"theme":'}} "dark",{{/patch}}
```

示例要求已有 JSON 文件的两个字段各自独占一行。本地密封保存 token 的整个后缀，包括引号和标点。只想共享解码后的 token 时，改用共享定义及 ` {{quote api_token}},` 这样的正文。

从可信目标填充私密片段，再完整记录：

```text
tuckin absorb home/.config/demo/client.json --seal=auth
tuckin absorb --whole home/.config/demo/client.json
tuckin diff --patch home/.config/demo/client.json
```

第二条命令创建完整 record 根并保留子声明。位置缺失、歧义或密文未填会在写源之前拒绝。未声明内容属于公开字面上下文，因此先声明所有需要保护的秘密。私密预览不显示内容。已有文件需要所有者专用访问保护时，首次预览可能显示 `repair`，执行 `apply --no-scripts FILE` 可落实该保护。

对已有目标，apply 只强制应用 theme。普通 absorb 回收两个声明值及其余完整上下文，保留共享引用和未变化的密文。在另一台机器目标缺失时，apply 用完整上下文及当前定义恢复，并验证每个选择器恰好找到自身输出的值。只有纯片段源仍需先初始化软件配置。

Diff 无差异表示没有待写入内容，不代表保存的 record 已包含软件的所有改动；使用 absorb 刷新。需要每次 apply 接管全文件时，将无参根 record 改成根 patch；全文件本地修改保护仍有效。改变根角色是显式改变写入范围，不是合并策略。

### 将表达式留给另一个程序

假设应用启动时会读取 `{{ env("HOME") }}`。在测试仓库中将下面的源保存为 `home/worker.conf`，确保目标文件尚不存在。

```handlebars
{{#record}}
sources = ['{{ env("HOME") }}/projects']
{{#patch prefix="threads = "}}4{{/patch}}
{{/record}}
```

运行 `tuckin apply --no-scripts home/worker.conf`。新文件会保留原表达式，并写入 `threads = 4`。以后只管理线程数。运行 `tuckin absorb home/worker.conf` 可刷新保存的上下文。想管理整份文件时，使用无参 `patch` 根即可，里面可以没有子声明。

在定位正文或普通模板中，写 `\{{ home }}` 才能保留 `{{ home }}`。在完整文档的上下文中，只需转义会冲突的标记，例如 `\{{! keep me }}`。如果应用还会将生成的文件作为模板求值，建议把凭据放在单独的非模板输入中。Tuckin 的 `quote` 无法关闭下游求值。

## 在多个文件中使用同一个私密值

只保存一份值，在使用处引用。在 `tuckin.toml` 已有的 `[data]` 表加入定义：

```toml
[data]
api_token = { seal = "" }
```

假设 TOML 客户端目标已有 `token =` 行，在 `home/.config/demo/client.toml` 写入：

```handlebars
{{#patch name="auth" prefix="token ="}} {{quote api_token}}{{/patch}}
```

在另一个源 `home/.config/demo/token.txt` 写入：

```handlebars
{{api_token}}
```

第一个消费者得到带引号的字符串；第二个得到原始值，以及源文件末尾的换行。`quote` 负责 JSON 或 TOML 字符串转义，不读取它们的结构。两个目标都会成为私密文件。

选择一种方式填充定义。直接输入值：

```text
tuckin edit tuckin.toml --seal=api_token
```

在隐藏提示中输入原始值，不加外围引号。空输入会被拒绝。也支持按字节读取重定向 stdin；shell 附加的换行会成为值的一部分。

或者采用可信的实际配置值：

```text
tuckin absorb home/.config/demo/client.toml --seal=auth
```

`auth` 是补丁名。Tuckin 沿引用找到 `api_token`，去掉固定空格、反解 `quote`，再把结果加密存入定义，保留原来的引用。回收要求引号采用 `quote` 输出的拼写；含义相同但转义不同的字符串会被拒绝。

准备好后部署使用处：

```text
tuckin apply --no-scripts home/.config/demo/client.toml home/.config/demo/token.txt
```

已有目标不同时，apply 可能保护它；按前面的比较与选择方法处理。共享由引用建立，不按相同文本推断。彼此独立的秘密应使用不同定义，即使当前值碰巧一样。

<a id="composed"></a>

## 同时管理独立连接与共享凭据

假设有文档同步和照片同步两组连接，每组各有一份客户端配置和一份供本地服务读取的密码文件。服务端把两组连接放在同一配置中，也会自行更新其他设置。这里使用演示文件，无需运行同步软件或服务器。

分别决定三个问题：

| 问题 | 本例的选择 |
| --- | --- |
| 恢复时需要保存什么？ | 完整客户端与服务端配置，以及两份密码文件。 |
| Apply 可以修改已有文件的哪些内容？ | 完整客户端配置和密码文件；服务端只修改声明的用户名。 |
| 哪些位置使用同一个值？ | 同组客户端与服务端引用同组定义；文档和照片使用各自独立的定义。 |

沿用前面已配置仓库和收件人的环境，只使用假数据。在仓库创建 `home/.config/sync-demo`，在实际目标创建对应的 `~/.config/sync-demo` 目录。先将下面的内容放入**实际目标** `~/.config/sync-demo/service.toml`：

```toml
[documents]
username = "documents-demo"
password-file = "documents-password.txt"
[photos]
username = "photos-demo"
password-file = "photos-password.txt"
[local]
scan-interval = 30
```

在 `tuckin.toml` 已有的 `[data]` 表加入四个定义：

```toml
[data]
documents_sync_username = { seal = "" }
documents_sync_password = { seal = "" }
photos_sync_username = { seal = "" }
photos_sync_password = { seal = "" }
```

名称表达连接对象、用途和字段。数据键在仓库内区分定义，片段名则属于单个源文件。这是命名习惯，没有新增语法或凭据分组功能。不需要保密的用户名也可以使用普通字符串。

在**来源** `home/.config/sync-demo/documents.toml` 写入：

```handlebars
{{#patch}}
{{#patch name="username" prefix="username ="}} {{quote documents_sync_username}}{{/patch}}
{{#patch name="password" prefix="password ="}} {{quote documents_sync_password}}{{/patch}}
{{/patch}}
```

用同样的来源创建 `home/.config/sync-demo/photos.toml`，将其中的 `documents_sync_` 替换为 `photos_sync_`。片段名仍用 `username` 和 `password`，文件路径已经区分连接。根 patch 管理完整客户端配置；其他设置应由应用维护的文件不适用这种根角色。

在 `home/.config/sync-demo/documents-password.txt` 写入：

```handlebars
{{documents_sync_password}}
```

在 `home/.config/sync-demo/photos-password.txt` 写入：

```handlebars
{{photos_sync_password}}
```

本例在两份密码来源末尾各保留一个 LF。定义只保存密码本身，`quote` 添加客户端所需的字符串语法，原始文件再添加自己的换行。Tuckin 不裁剪这两种表示。

在 `home/.config/sync-demo/service.toml` 写入两处声明：

```handlebars
{{#patch name="documents_username" prefix="username =" after_line="[documents]" before_line="[photos]"}} {{quote documents_sync_username}}{{/patch}}
{{#patch name="photos_username" prefix="username =" after_line="[photos]" before_line="[local]"}} {{quote photos_sync_username}}{{/patch}}
```

段落行限定了重复 `username =` 前缀的搜索范围。它们是文本标记，不是 TOML 键查询。片段名用于选择操作，不负责定位目标文本；同一来源里的两个名字需要能够区分。

通过客户端片段填充定义：

```text
tuckin edit home/.config/sync-demo/documents.toml --seal=username
tuckin edit home/.config/sync-demo/documents.toml --seal=password
tuckin edit home/.config/sync-demo/photos.toml --seal=username
tuckin edit home/.config/sync-demo/photos.toml --seal=password
```

用户名提示分别输入 `documents-demo`、`photos-demo`，与已有服务端文件一致；其余提示输入演示密码。每条回执会给出实际定义，例如 `data.documents_sync_password`。此时实际目标尚未改变。

保存服务端完整上下文，然后部署五份来源：

```text
tuckin absorb --whole home/.config/sync-demo/service.toml
tuckin apply --no-scripts home/.config/sync-demo
tuckin diff home/.config/sync-demo
```

Absorb 为服务端来源添加根 record，保留两个绑定。Apply 创建客户端和密码文件，并为服务端文件落实私密保护。再次 apply 应不写入，diff 应以 0 退出，预览不显示密码。若客户端或密码目标原本就存在且内容不同，应先按前面的比较流程决定保留哪份。

只修改文档同步密码时：

```text
tuckin edit home/.config/sync-demo/documents.toml --seal=password
tuckin apply --no-scripts home/.config/sync-demo/documents.toml home/.config/sync-demo/documents-password.txt
```

Edit 沿引用找到 `documents_sync_password`，apply 只部署选中的使用处。即使两组密码先前碰巧相同，照片同步也不改变。修改文档同步用户名时，选择 `--seal=username`，再部署其客户端与共用的服务端配置。真实应用需要重新读取凭据时，由用户另行操作。

如果直接改过文档同步客户端，可在部署历史能辨认改动时使用普通 absorb。明确选择这份实际副本作为准值时：

```text
tuckin absorb home/.config/sync-demo/documents.toml --seal=password
tuckin apply --no-scripts home/.config/sync-demo/documents-password.txt
```

这会更新共享定义，不是在客户端来源中再保存一份密码。两个使用处分别改成不同值时，需要这种显式选择；不会猜测谁最后修改，也不会自动部署全部消费者。

现在把实际服务端的 `scan-interval` 从 30 改为 60。Diff 仍然干净，因为这个字段没有写入意图。Apply 保留修改，但仓库里的记录仍是 30，需要回收才会刷新：

```text
tuckin absorb home/.config/sync-demo/service.toml
```

回收后，缺失的服务端文件会恢复为 60，并使用当前凭据定义；已有目标仍只更新两处用户名。在另一台机器上恢复仓库与身份后，apply `home/.config/sync-demo` 即可创建全部五个文件。Tuckin 恢复配置，不创建外部账户，也不启动应用。

段落标记改名或重复时，需要修改定位或恢复预期布局。`E-PA1` 不会退回整文件替换。完整回收前也要声明新增的敏感字段；字面上下文里的未识别秘密不会自动加密。准备出错不写入文件，后续发布失败则可能保留已完成写入。共享定义不会使多个文件成为一项事务。

## 从多个使用处回收修改

修改实际文件后，普通 `absorb PATH` 回收源能表达的变化。简单共享引用会更新定义并保留引用。部署记录可避免未修改的旧消费者覆盖较新的定义。其他使用处只有 apply 后才改变。

如果多个使用处分别改成了不同值，或者没有记录说明哪份发生过变化，用 `absorb FILE --seal=NAME` 选择可信输入。也可以用 `edit tuckin.toml --seal=KEY` 直接提供值。另一个有独立改动的消费者仍受 apply 保护，审阅后选择精确覆盖才会替换。

原始文件的固定文本和行尾必须与源匹配。Tuckin 不裁剪值。如果密码文件的 CRLF 不应成为密码的一部分，优先从带引号的标量字段回收。由多个输入计算的模板没有通用逆运算，应修改其定义。

## 保存不需要共享的私密内容

私密文件可以整文件加密；独立管理的文本区间可以使用本地密文。例如目标已有两个唯一的注释标记：

```handlebars
{{#patch name="private" after_line="# private:start" before_line="# private:end"}}{{#seal}}{{/seal}}{{/patch}}
```

用 `tuckin absorb FILE --seal=private` 填充，`FILE` 换成该源路径。它捕获两个标记行之间的内容，包括内容行的行尾，标记行保留。本地密文接管整个正文；需要引用或 `quote` 这样的独立文本编码时，适合使用数据定义。

编辑整文件密文时，运行 `tuckin edit home/.config/demo/private.txt`。把 `EDITOR` 设为可信且等待关闭文件的程序，例如 `code --wait`。Tuckin 打开受保护的临时明文文件，Windows 需要本地 NTFS。普通 edit 也会在该保护会话中展开有效补丁源里的本地密文，保存时重新加密修改过的正文。因此，多行私密区间可以直接在编辑器中修改，不必通过 shell 传递内容。

共享数据引用在编辑器中仍保持引用。不使用编辑器、只选择一个值时，用 `edit FILE --seal=NAME`；直接更新定义时，用 `edit tuckin.toml --seal=KEY`。损坏源仍可作为文本打开修复；无法读取其源布局时，不会展开密文。

## 恢复文件或更换密钥

分别恢复仓库和身份。先初始化补丁所需的应用文件，再部署。机器相关授权可能需要重新完成。没有 Git 时，解压仓库快照后运行 `tuckin status`；只有 `init --from` 需要 Git。

修改 `identity_file` 是选择本机私钥，修改 `recipients` 是选择新密文允许谁解开。两者都不会重写已有密文。

| 目标 | 方法 |
| --- | --- |
| 修改密码或 token | 用 `edit FILE --seal[=NAME]` 输入，或用 `absorb FILE --seal[=NAME]` 回收可信值，随后部署使用处。 |
| 保持值，更换加密密钥 | 按[两阶段轮换](spec.zh-CN.md#rotation)运行 `tuckin edit --rekey`。不提供路径时，包括未激活数据层、被忽略的源和原生归档。 |
| 旧钥丢失后恢复 | 配置新收件人，对可信可读目标运行 `absorb FILE --seal=NAME --rekey`，不用旧钥解密而采用目标值。 |

轮换期间保留新旧身份。丢钥恢复必须有可读副本，只生成新钥无法找回秘密。`edit --rekey` 保持仓库明文，`absorb --rekey` 采用实际部署值，可能改变明文。

## 命令停止时

| 问题 | 下一步 |
| --- | --- |
| Apply 保护本机修改 | 比较后，absorb 保留目标，或选择精确覆盖以保留源。 |
| 补丁找不到范围 | 确认目标存在、前缀或标记唯一匹配。恢复预期布局或修改定位。 |
| Absorb 无法反解值 | 选择可信的简单引用，或编辑定义；检查固定标点、行尾和引号拼写。 |
| 密文尚未填充 | 用显式 edit 或 absorb 填充；普通 absorb 跳过未填正文。 |
| 身份缺失或不可用 | 恢复身份，或从可信目标恢复值；不要直接覆盖身份文件。 |
| 私密内容未变但显示 `repair` | Apply 恢复仅所有者权限；这不表示密文损坏。 |

回收操作先准备源更新，再写入。准备失败不写入源；后续 I/O 失败可能已有写入完成。重试前阅读报告的路径。命令不提供跨全部文件的事务。
