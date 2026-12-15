# NekoWatch 品牌资源

NekoWatch（猫哨）是一款为 Clash Verge Rev 用户打造的第三方节点监测与自动切换助手。主标志采用左倾 12° 的 B2 侧耳猫，眼睛为镂空竖瞳，主色为鸢尾紫 `#6854DE`。「需关注」使用警觉圆眼。

## 快速取用

打开 [离线图标页](NekoWatch-Brand.html)，选择主标志或托盘状态、背景和尺寸，再下载所需的 SVG、PNG 或 ICO。此页内嵌全部图标，可单独离线使用。另有[四页品牌规范](NekoWatch-Brand.pdf)。

| 用途 | 资源 | 说明 |
| --- | --- | --- |
| 主标志 | [NekoWatch.svg](NekoWatch.svg) | 正方形透明画布，倾角与留白已包含在内 |
| EXE、安装程序、快捷方式 | [NekoWatch.ico](NekoWatch.ico) | 16、20、24、32、40、48、64、128、256 px |
| 文档或窗口 | [app/](app/) | 上述 9 档透明 PNG 加 512 和 1024 px |
| 浅色任务栏 | [tray/light/](tray/light/) | 深色前景，按状态分目录 |
| 深色任务栏 | [tray/dark/](tray/dark/) | 亮色前景，按状态分目录 |
| 程序读取 | [brand.json](brand.json) | UTF-8，路径均相对于本目录 |

## 托盘状态与颜色

以任务栏实际背景选择 `light` 或 `dark`。两套图形一致，配色随背景调整。主题名称指背景，图标外部和眼睛留白均透明。状态名称和键与后台的 `Health` 枚举对应。

| 键 | 状态 | 图形 | 浅色背景 | 深色背景 |
| --- | --- | --- | --- | --- |
| `Good` | 监测中 | 竖瞳 | `#008568` | `#44DFB3` |
| `Attention` | 需关注 | 警觉圆眼 | `#B86200` | `#FFBA52` |
| `Fault` | 检测异常 | 叉眼 | `#D13550` | `#FF7487` |
| `Paused` | 已暂停 | 闭眼 | `#69758A` | `#B0BBCE` |
| `Locked` | 已锁定 | 锁形 | `#7050D7` | `#B6A1FF` |
| `Starting` | 正在连接 | 三点 | `#2866D7` | `#76B6FF` |

## 文件选择

每组托盘 ICO 含 16、20、24、32、48 px 五个尺寸，透明 PNG 另有 128 px 展示图。小尺寸版在需要时单独调整眼圈、线宽或锁扣。用图时优先选择对应尺寸的 PNG 或 ICO 帧。

使用矢量文件时，先按实际像素宽度检查 `optical` 字段，有对应项就用该文件，其余尺寸用 `svg`。例如深色任务栏的 16 px 警觉圆眼，对应 `tray.Attention.dark.optical["16"]` 及 [专用 SVG](tray/dark/attention/attention-dark-16.svg)。可直接选用 [16 px PNG](tray/dark/attention/attention-dark-16.png) 或 [多尺寸 ICO](tray/dark/attention/attention-dark.ico)。

保持画布比例和方向。小图不要额外增加底板、描边、阴影或角标。状态说明应同时提供文字提示。文件校验值见 [SHA256SUMS.txt](SHA256SUMS.txt)，清单不包含自身。

