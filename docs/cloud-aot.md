# Cloud AOT Pre-Compilation (`tools/cloud-aot.sh`)

## 背景与 PW4 实测数据

在单核 i.MX6SL (480–512 MB RAM) 上本地运行 `dex2oat` 编译大型商业 APK 会触发严重内存与 CPU 瓶颈：
- **墨墨背单词 (`com.maimemo.android.momo` 5.6.15)**：单 `classes.dex` 73.5 MB，`interpret-only` 冷启动需 ~34–37s，ART GC 单次停顿 2.8–3.6s。
- **不背单词 (`cn.com.langeasy.LangEasyLexis` 5.11.10)**：带爱加密壳，安装时触发 `Checksum mismatch for dex base.apk` 退回纯解释执行，冷启动 ~46s，GC 停顿 642–843ms。

通过**云端预编译（Cloud AOT）**：在高性能宿主/构建机上完成 `dex2oat` 并打包 `{base.odex, base.art, meta.txt}`，Kindle 宿主侧的 `aot_fetch_pkg()`（`host/*/boot/lib/slim.sh`）直接校验 `apk_sha256` 与 `boot_art_sha256` 后原子落盘，实现 **0 秒本地 dex2oat**。

## 零哈希快路径优化（`slim.sh`）

`aot_fetch_pkg()` 优化为**先拉取/读取 300s 本地缓存的 `aot-index.json`**，仅当包名存在于索引中时才计算 120–135 MB `base.apk` 的 SHA-256；未收录包直接返回 `1`（0 MB 哈希开销，单核 PW4 每次跳过 5–15 秒）。

## 用法

```sh
# 1. 打包预编译产物并生成/合并 aot-index.json
sh tools/cloud-aot.sh package \
  --pkg com.maimemo.android.momo \
  --apk base.apk --boot-art boot.art \
  --odex base.odex --art base.art \
  --out-dir /tmp/aot-repo --base-url http://127.0.0.1:8788

# 2. 校验索引与压缩包 SHA-256 / meta.txt 一致性
sh tools/cloud-aot.sh verify --index /tmp/aot-repo/aot-index.json --dir /tmp/aot-repo

# 3. 本地或局域网启动静态服务，配合设备上 AOT_INDEX_URL 测试
sh tools/cloud-aot.sh serve --dir /tmp/aot-repo --port 8788
```
