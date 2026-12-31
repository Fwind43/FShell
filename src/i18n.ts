/** English text is the key, so anything without an entry here is shown in English. */
const zh: Record<string, string> = {
  // index.html
  "Files": "文件",
  "Type in all": "同时输入",
  "Type in all terminals at once": "在所有终端中同时输入",
  "Receives what you type in the other terminals": "接收你在其他终端中输入的内容",
  "Appearance": "外观",
  "Font and colors of the terminal": "终端的字体和配色",
  "Color scheme": "配色",
  "Font": "字体",
  "Text size": "字号",
  "Default": "默认",
  "Black": "黑色",
  "Reset": "恢复默认",
  "Find": "查找",
  "Forwards": "转发",
  "Connect": "连接",
  "New": "新建",
  "Start a session": "开始会话",
  "Home": "主页",
  "Previous": "上一个",
  "Next": "下一个",
  "Commands": "命令",
  "Upload": "上传",
  "Upload folder": "上传文件夹",
  "New folder": "新建文件夹",
  "Follow terminal folder": "跟随终端目录",
  "Port forwards": "端口转发",
  "Type": "类型",
  "Local (-L)": "本地 (-L)",
  "Remote (-R)": "远程 (-R)",
  "Dynamic SOCKS5 (-D)": "动态 SOCKS5 (-D)",
  "Listen address": "监听地址",
  "Listen port": "监听端口",
  "Target host": "目标主机",
  "Target port": "目标端口",
  "Add": "添加",
  "Save with session": "随会话保存",
  "Close": "关闭",
  "New session": "新建会话",
  "Serial": "串口",
  "Host": "主机",
  "Port": "端口",
  "User": "用户名",
  "Password": "密码",
  "Forget the saved password and passphrase": "删除已保存的密码和口令",
  "Private key path": "私钥路径",
  "Add jump host (SSH gateway)": "添加跳板机（SSH 网关）",
  "Connect through another SSH server, also called an SSH gateway": "经由另一台 SSH 服务器连接，也叫 SSH 网关",
  "Jump host": "跳板机主机",
  "Jump user": "跳板机用户名",
  "Jump key path": "跳板机私钥路径",
  "Same as the session": "与会话相同",
  "Remove jump host": "移除此跳板机",
  "Forward X11 to this computer": "把 X11 转发到这台电脑",
  "The password goes to your system credential store, not to a file.": "密码保存在系统的凭据库里，不会写进文件。",
  "Serial port": "串口",
  "VNC is not encrypted. Anyone on the way can see the screen and what you type. A jump host protects the way up to it.":
    "VNC 不加密，途中的人能看到画面和你输入的内容。经由跳板机连接时，到跳板机为止的这一段是加密的。",
  "Telnet is not encrypted. Anyone on the way can read what you type, passwords included.":
    "Telnet 不加密，途中的人能看到你输入的内容，包括密码。",
  "Baud rate": "波特率",
  "Data bits": "数据位",
  "Stop bits": "停止位",
  "Parity": "校验",
  "None": "无",
  "Odd": "奇校验",
  "Even": "偶校验",
  "Flow control": "流控",
  "Name": "名称",
  "Group": "分组",
  "Save and connect": "保存并连接",
  "Save": "保存",
  "Cancel": "取消",
  "Saved sessions": "已保存的会话",
  "Toggle saved sessions": "显示或隐藏已保存的会话",
  "Sessions": "会话",
  "Main menu": "主菜单",
  "Terminal": "终端",
  "View": "查看",
  "Settings": "设置",
  "Help": "帮助",
  "Larger text": "放大文字",
  "Smaller text": "缩小文字",
  "Side panel": "侧栏",
  "Tools": "工具",
  "No macros yet. Recorded macros are listed here.": "还没有宏。录制后会列在这里。",
  "Move files to the other side": "把文件面板移到另一侧",
  "New local terminal": "新建本地终端",
  "Remote files": "远程文件",
  "SSH address": "SSH 地址",
  "Use a private key file": "使用私钥文件",
  "Find a session": "查找会话",
  "Keyboard shortcuts": "快捷键",
  "Find in terminal": "在终端中查找",
  "Match case": "区分大小写",
  "Columns × rows": "列 × 行",
  "Show or hide the server monitor": "显示或隐藏服务器监控",
  "CPU {}%": "CPU {}%",
  "Memory {}%": "内存 {}%",
  "Disk {}%": "磁盘 {}%",
  "Processor use": "处理器占用",
  "{} of {} in use": "已用 {}，共 {}",
  "Received by the server": "服务器接收",
  "Sent by the server": "服务器发送",
  "Terminal keys": "终端按键",
  "Parent folder": "上级文件夹",
  "Remote path": "远程路径",
  "Refresh": "刷新",
  "Transfers": "传输",
  "Any free port": "任意空闲端口",
  "Open these forwards every time this session connects": "每次连接这个会话时都打开这些转发",
  "Host name or address, without the user": "主机名或地址，不含用户名",
  "Needs an X server on this computer, such as VcXsrv, Xming or XQuartz": "这台电脑上需要有 X 服务器，例如 VcXsrv、Xming 或 XQuartz",
  "Find a command, tab or session": "查找命令、标签页或会话",
  "Results": "结果",

  // Commands and shortcuts
  "Connect to an SSH address": "连接 SSH 地址",
  "Copy selection": "复制选中内容",
  "Split right": "向右拆分",
  "Split down": "向下拆分",
  "Close pane": "关闭窗格",
  "Show or hide sessions": "显示或隐藏会话",
  "Show or hide files": "显示或隐藏文件",
  "Local": "本地",
  "Local terminal": "本地终端",
  "All commands": "所有命令",
  "Next tab": "下一个标签页",
  "Move between panes": "在窗格间移动",
  "Larger or smaller text": "放大或缩小文字",
  "Usual text size": "恢复默认字号",
  "Go to {}": "转到 {}",
  "Open tab": "已打开的标签页",
  "No matches.": "没有匹配项。",
  "No matches": "没有匹配项",

  // Files and transfers
  "Loading files": "正在加载文件",
  "This folder is empty.": "这个文件夹是空的。",
  "Rename {}": "重命名 {}",
  "Rename": "重命名",
  "Delete {}? This cannot be undone.": "删除 {}？此操作无法撤销。",
  "Delete {} and everything in it? This cannot be undone.": "删除 {} 及其中的所有内容？此操作无法撤销。",
  "Delete": "删除",
  "Download {} into": "选择 {} 的下载位置",
  "This name is not valid UTF-8, so it cannot be used here.": "这个名称不是有效的 UTF-8，无法在这里使用。",
  "Download": "下载",
  "Saving": "正在保存",
  "Not saved": "没有保存",
  "Unsaved changes": "有未保存的修改",
  "Overwrite": "覆盖",
  "Discard": "放弃修改",
  "Discard the changes to {}?": "放弃对 {} 的修改吗？",
  "{} Overwrite it with your version?": "{}要用你的版本覆盖吗？",
  "This file mixes line endings. Saving makes them all the same.": "这个文件混用了多种换行符，保存后会统一成一种。",
  "Create": "创建",
  "Upload {}": "上传 {}",
  "Download {}": "下载 {}",
  "Cancelling": "正在取消",
  "Starting": "正在开始",
  "{} Merge into it and replace files with the same name?": "{}要合并进去并替换同名文件吗？",
  "Merge": "合并",
  "{} already exists. Replace it?": "{} 已存在。要替换吗？",
  "Replace": "替换",
  "Done, {} not copied": "已完成，{} 项未复制",
  "Done": "已完成",
  "Dismiss": "关闭",
  "and {} more": "还有 {} 项",

  // Port forwards
  "Local {} to {} (server side)": "本地 {} 到 {}（服务器一侧）",
  "Remote {} to {} (this side)": "远程 {} 到 {}（本机一侧）",
  "SOCKS5 on {}": "SOCKS5，监听 {}",
  "Remove": "移除",
  "Remove {}": "移除 {}",
  "Saved": "已保存",

  // Terminal panes and tabs
  "First connection to {}. Check this fingerprint with the server owner.": "首次连接 {}。请向服务器管理员核对这个指纹。",
  "Trust and connect": "信任并连接",
  "Continue": "继续",
  "{} and save this session": "{}并保存会话",
  "Session ended.": "会话已结束。",
  "Session ended with code {}.": "会话已结束，退出码 {}。",
  "Forget old key": "删除旧密钥",
  "Reconnect": "重新连接",
  "Duplicate": "复制",
  "Close others": "关闭其他标签页",
  "Close {}": "关闭 {}",
  "Tab name": "标签页名称",
  "Drag to resize, double-click to reset": "拖动调整宽度，双击恢复默认",
  "Sessions width": "会话栏宽度",
  "Files width": "文件栏宽度",
  "Ctrl, for the next key": "Ctrl，作用于下一个按键",
  "Left": "左",
  "Down": "下",
  "Up": "上",
  "Right": "右",

  // Saved sessions
  "Connect to {}": "连接 {}",
  "Connected": "已连接",
  "No saved sessions yet.": "还没有保存的会话。",
  "Clear search": "清除搜索",
  "No matching sessions.": "没有匹配的会话。",
  "Edit": "编辑",
  "{} copy": "{} 副本",
  "Delete {}": "删除 {}",
  "Keep": "保留",
  "Actions for {}": "{} 的操作",
  "Edit session": "编辑会话",
  "Saved. Leave empty to keep it": "已保存，留空则不变",
  "Optional, asked when needed": "可选，需要时会询问",

  // Status bar
  "Connecting": "正在连接",
  "Waiting for your answer": "等待你的回应",
  "Disconnected": "已断开",
  "No open session": "没有打开的会话",
  "{} port forward": "{} 个端口转发",
  "{} port forwards": "{} 个端口转发",

  // Clipboard
  "Paste": "粘贴",
  "Paste {} lines? The shell may run each line at once.": "要粘贴 {} 行吗？Shell 可能会立即逐行执行。",

  // Import
  "Import from MobaXterm": "从 MobaXterm 导入",
  "OK": "确定",
  "User name on {}": "{} 的用户名",
  "Sessions imported: {}": "已导入会话：{} 个",
  "Already saved: {}": "之前已保存：{} 个",
  "This file has no sessions. In MobaXterm, right-click “User sessions” and export them to a file.":
    "这个文件里没有会话。请在 MobaXterm 里右键“User sessions”，把会话导出成文件。",
  "Passwords are not imported. Enter each one when you connect, and FShell can remember it.":
    "密码不会导入。首次连接时输入，可以选择记住。",
  "Not imported, FShell cannot open these:": "未导入，FShell 打不开这些：",
  "Imported without these settings:": "已导入，但缺少这些设置：",
  "view only": "只看不操作",
  "proxy": "代理",
  "gateway": "网关（跳板机）",
  "command": "登录后执行的命令",
  "start folder": "起始目录",
  "saved login": "MobaXterm 里保存的凭据，请核对用户名",
  "line settings": "部分串口参数，请核对",
  "user name": "用户名",
  "serial": "没有写明串口",
  "other": "其他类型",
  "Macros": "宏",
  "Macro": "宏",
  "Record and play back what you type": "录制并回放你输入的内容",
  "Stop recording": "停止录制",
  "Record a macro": "录制宏",
  "Record a macro, or stop recording": "录制宏或停止录制",
  "Edit a macro": "编辑宏",
  "Play “{}”": "回放“{}”",
  "Save macro": "保存宏",
  "Stop": "停止",
  "Play macro": "回放宏",
  "What to type": "输入内容",
  "Delete the macro {}?": "删除宏 {}？",
  "Each line break is Enter. Codes such as \\x1b (Esc) and \\x03 (Ctrl+C) stand for other keys.": "每个换行代表一次回车。\\x1b（Esc）、\\x03（Ctrl+C）这类代码代表其他按键。",
  "This is saved to a file as plain text, so remove any password you typed.": "内容会以明文保存到文件，请删掉其中输入过的密码。",
};

/** Messages from the Rust side. The first match wins, so the more specific ones come first. */
const errors: Record<string, string> = {
  "The host key of {} has changed (now {}). Someone may be intercepting the connection. If the change is expected, forget the old key and connect again.":
    "{} 的主机密钥已改变（现在是 {}）。连接可能正被人截获。如果这个改变在意料之中，请删除旧密钥后重新连接。",
  "Host key was not accepted.": "主机密钥未被接受。",
  "The certificate of {} has changed (now {}). Someone may be intercepting the connection. If the change is expected, forget the old key and connect again.":
    "{} 的证书已改变（现在是 {}）。连接可能正被人截获。如果这个改变在意料之中，请删除旧密钥后重新连接。",
  "Certificate was not accepted.": "证书未被接受。",
  "Kerberos sign-in is not supported": "不支持 Kerberos 登录",
  "The server redirects to another server, which is not supported yet.": "服务器要求转到另一台服务器，目前还不支持。",
  "The server does not accept this kind of remote desktop connection": "服务器不接受这种远程桌面连接",
  "Could not encrypt the connection": "无法加密连接",
  "The server did not show a certificate.": "服务器没有出示证书。",
  "The certificate of the server has no usable key.": "服务器证书中没有可用的密钥。",
  "Sign-in failed. Check the user name and password": "登录失败。请检查用户名和密码",
  "Sign-in failed. Check the password.": "登录失败。请检查密码。",
  "The server refused the connection": "服务器拒绝了连接",
  "The server only offers sign-in methods that are not supported. Allow VNC password authentication on it.":
    "服务器只提供不支持的登录方式。请在服务器上允许 VNC 密码验证。",
  "The desktop of the server is too large.": "服务器的桌面太大。",
  "The server does not answer": "服务器没有响应",
  "Authentication cancelled.": "已取消身份验证。",
  "Password": "密码",
  "Key passphrase": "私钥口令",
  "Remember password": "记住密码",
  "Remember passphrase": "记住口令",
  "This session was changed or deleted, so the password was not saved.": "会话已被修改或删除，密码没有保存。",
  "Cannot unlock the private key": "无法解锁私钥",
  "Cannot read private key {}": "无法读取私钥 {}",
  "Authentication failed for {}.": "{} 身份验证失败。",
  "Connection to {} timed out.": "连接 {} 超时。",
  "Cannot reach {} through {}": "无法通过 {1} 连接到 {0}",
  "Cannot reach {}": "无法连接到 {}",
  "SSH handshake failed": "SSH 握手失败",
  "The server refused it.": "服务器拒绝了请求。",
  "Failed to open channel (ConnectFailed)": "服务器连不上这个地址。",
  "Failed to open channel (AdministrativelyProhibited)": "服务器不允许转发到这个地址。",
  "The server refused to start a shell.": "服务器拒绝启动 shell。",
  "Connection lost.": "连接已断开。",
  "The session is not connected.": "会话未连接。",
  "The session is closed.": "会话已关闭。",
  "The session was closed.": "会话已关闭。",
  "Server port {} is already forwarded.": "服务器端口 {} 已经在转发。",
  "The server refused to listen on port {}": "服务器拒绝监听端口 {}",
  "Cannot listen on {}": "无法监听 {}",
  "The server kept its port open": "服务器没有关闭它的端口",
  "Cannot open the system credential store": "无法打开系统凭据库",
  "Cannot remove the saved password": "无法删除已保存的密码",
  "Cannot save the password": "无法保存密码",
  "Cannot read the saved password": "无法读取已保存的密码",
  "This session is no longer saved.": "这个会话已不在保存列表中。",
  "{} data bits are not supported.": "不支持 {} 位数据位。",
  "{} stop bits are not supported.": "不支持 {} 位停止位。",
  "Could not open {}": "无法打开 {}",
  "The device was disconnected": "设备已断开",
  "The server did not answer in time": "服务器没有及时响应",
  "Could not connect to {}:{}": "连不上 {}:{}",
  "The connection was lost": "连接已断开",
  "Could not write to the device": "无法写入设备",
  "The server does not offer SFTP.": "服务器不提供 SFTP。",
  "SFTP did not start": "SFTP 未能启动",
  "The directory name is not UTF-8": "目录名不是 UTF-8",
  "The file name is not UTF-8": "文件名不是 UTF-8",
  "The file ended early, after {} of {} bytes.": "文件提前结束，只读到 {} / {} 字节。",
  "Not a file path": "不是文件路径",
  "The folder {} already exists.": "文件夹 {} 已存在。",
  "{} already exists.": "{} 已存在。",
  "{} is a directory.": "{} 是一个目录。",
  "{} is not a file.": "{} 不是文件。",
  "{} is not a text file.": "{} 不是文本文件。",
  "{} is larger than 2 MB. Download it to edit it.": "{} 超过 2 MB，请下载后编辑。",
  "{} is not UTF-8 text. Download it to edit it.": "{} 不是 UTF-8 文本，请下载后编辑。",
  "{} changed on the server since it was opened.": "{} 打开之后在服务器上被改过。",
  "The upload was kept as {}": "已上传的内容保留为 {}",
  "{}: the name cannot be used here": "{}：这个名称无法在这里使用",
  "{}: link to a folder": "{}：指向文件夹的链接",
  "{}: not a regular file": "{}：不是普通文件",
  "{}: another file has the same name here": "{}：这里已有同名文件",
  "{}: the name is not valid Unicode": "{}：名称不是有效的 Unicode",
  "Cannot create {}": "无法创建 {}",
};

export type Language = "zh" | "en";

const stored = localStorage.getItem("language");
let language: Language =
  stored === "zh" || stored === "en" ? stored : navigator.language.toLowerCase().startsWith("zh") ? "zh" : "en";

function fill(text: string, values: (string | number)[]): string {
  let next = 0;
  return text.replace(/\{(\d*)\}/g, (_, at: string) => String(values[at ? Number(at) : next++]));
}

/** Translates `text` and puts `values` in place of each `{}`, in order. `{1}` picks one by index. */
export function t(text: string, ...values: (string | number)[]): string {
  return fill((language === "zh" && zh[text]) || text, values);
}

let patterns: [RegExp, string][] | undefined;

/** Translates a message from the Rust side for display. Compare against the original, not this. */
export function errorText(error: unknown): string {
  const text = String(error);
  if (language !== "zh") return text;
  patterns ??= Object.entries(errors).map(([from, to]) => {
    const body = from.replace(/\.$/, "").split("{}").map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("(.+?)");
    // Rust appends the cause after a colon.
    return [new RegExp(`^${body}\\.?(?:: ([\\s\\S]+))?$`), to];
  });
  for (const [pattern, to] of patterns) {
    const found = pattern.exec(text);
    if (!found) continue;
    const cause = found.pop();
    const main = fill(to, found.slice(1));
    return cause ? `${main.replace(/。$/, "")}：${errorText(cause)}` : main;
  }
  return text;
}

/** Text and attributes of index.html, kept in English so the language can change back. */
const fixed: { text: string; set: (text: string) => void }[] = [];
const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
while (walker.nextNode()) {
  const node = walker.currentNode as Text;
  const text = node.data.trim();
  const [before, after] = text ? node.data.split(text) : [];
  if (text in zh) fixed.push({ text, set: (value) => (node.data = before + value + after) });
}
for (const name of ["title", "aria-label", "placeholder"]) {
  for (const el of document.body.querySelectorAll(`[${name}]`)) {
    // A shortcut in brackets stays as it is.
    const [, text, keys = ""] = /^(.*?)( \((?:Ctrl|Esc)[^)]*\))?$/.exec(el.getAttribute(name)!)!;
    if (text in zh) fixed.push({ text, set: (value) => el.setAttribute(name, value + keys) });
  }
}

function apply(): void {
  document.documentElement.lang = language === "zh" ? "zh-CN" : "en";
  for (const { text, set } of fixed) set(t(text));
}
apply();

export const currentLanguage = () => language;

/** Runs `draw` now and after every change of language. */
export function onLanguage(draw: () => void): void {
  draw();
  document.addEventListener("language", draw);
}

export function setLanguage(to: Language): void {
  language = to;
  localStorage.setItem("language", to);
  apply();
  document.dispatchEvent(new Event("language"));
}
