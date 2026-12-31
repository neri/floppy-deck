# exFAT 対応計画と完了記録

**2026-12-30、M5Stack CoreS3 の通常モードでの exFAT 対応は一旦完了。**
工場出荷時に exFAT でフォーマットされた SDXC を、FAT32 に再フォーマットせずに使えるようにした。目的は入手しやすいカードでフロッピーイメージを読み込めること。

カードの準備と操作は [HARDWARE.md](HARDWARE.md#exfat-の準備と確認)、設計と 40 MHz の実測値は [DESIGN.md](DESIGN.md) を参照。
本書には当初の計画に対する採用仕様、判断理由、確認済みの範囲を残す。

| 段階 | 結果 |
|---|---|
| E0 調査 | exfat-embedded 0.1.3 を固定採用。実カードのコピーとテスト用ボリュームで検証 |
| E1 読み出しとイメージの読み書き | 一覧、挿入、情報表示、自動挿入、連続配置と断片化の両方に対応 |
| E2 設定の保存 | PC で用意した既存の `FLPDECK.CFG` に固定長で保存 |
| E3 文書 | CoreS3 の画面操作、制約、Linux と Windows での確認状況を反映 |

## 1. 概要

| 機能 | FAT16 / FAT32 | exFAT |
|------|--------------------|------------------|
| フォルダの一覧 | embedded-sdmmc | exfat-embedded の `read_directory` |
| 表示名 | LFN（なければ 8.3 形式の名前） | ファイル名（UTF-16）。ASCII 以外は `?` |
| イメージの挿入、読み書き | 自前で FAT をたどり Extent を作る → 生ブロックで読み書き | **同じ**。開始クラスタと NoFatChain の印はライブラリから得て、範囲一覧は自前で作る（4.5 節） |
| 情報表示（ディスク名をタップ） | 挿入中のディスクの先頭を読む | 同じ |
| 設定ファイルの読み込み | embedded-sdmmc | exfat-embedded の `open` / `read` |
| 設定ファイルの保存 | embedded-sdmmc で作り直す | **既存のファイルにだけ、同じサイズで上書きする**（E2、6 章） |
| 空イメージの作成 | Files の「＋」 | **対象外**（7 章）。「＋」は非表示 |
| 読み取り専用属性 → 書き込み禁止 | あり | **なし**（ライブラリが属性を返さない。4.3 節）。保護には RO または RAM を使う |
| SD リーダーモード | ファイルシステムに触らない | カード全体を PC に公開 |

### 1.1 やらないこと

- exFAT のメタデータを書くこと全般（ファイルの作成、サイズの変更、削除、名前の変更）
- 空イメージの作成（7 章）
- GPT のカード（embedded-sdmmc の FAT 側も非対応。SD の規格では SDXC の出荷時フォーマットは MBR）
- 第 1 パーティション以外のボリューム
- セクタ長が 512 バイト以外のボリューム
- TexFAT（FAT が 2 つあるボリューム）
- ASCII 以外のファイル名の表示（`?` に置換）

---

## 2. 実装の分担

- [Browser](../src/storage/browser.rs) がボリュームの判別、一覧表示、パスの復元を担当する。FAT16 / FAT32 は embedded-sdmmc、exFAT は [読み取り専用アダプター](../src/storage/exfat.rs) を使う。
- [fat](../src/storage/fat.rs) がファイルの物理ブロック範囲を求める。[ImageDisk](../src/storage/image.rs) はその範囲内でイメージを読み書きする。
- [Drive](../src/model.rs) が Files の「＋」の表示可否や、設定を保存できない場合の処理を決める。SD reader はファイルシステムを開かない独立したモード。

## 3. ライブラリ: exfat-embedded 0.1.3

### 3.1 選んだ理由

候補の比較は 2026-12-03 に行った（exfat-slim、embedded-exfat、lamexfat、exfat-fs、ChaN FatFs のバインディング）。exfat-embedded を選んだ理由:

- `no_std`、alloc 不要、**依存 crate なし**。ライセンスは MIT または Apache-2.0
- MBR を自分で読み、パーティションタイプ 0x07 のボリュームを見つける
- `DirectoryEntry` の公開フィールドから `first_cluster`、`no_fat_chain`、`valid_length`、`data_length`、`is_directory` が取れる。**範囲一覧を自前で作るのに必要なものがそろう**
- 内部にキャッシュを持たない（512 バイトの作業領域は呼ぶ側が渡す）。USB から生ブロックで書いても、ライブラリが古い内容を持ち続けることがない
- 0.1.3 は同期 API（`BlockDevice` トレイト）。今の SD アクセス（同期、`RefCell`）とそのまま合う
- 128KiB 以上の大きなクラスタを前提に、ディレクトリを 1 セクタずつ読む作りになっている

### 3.2 バージョンの固定

[Cargo.toml](../Cargo.toml) では `exfat-embedded = "=0.1.3"` に固定した。同期 API を使用する。公開パッケージの `.cargo_vcs_info.json` が指すコミットは `7f93c06f743bd94a56f1d8fb95e2bf1371f8084c`。更新時は同期 API の互換性と 7 章の制約を再確認する。

### 3.3 使う API と使わない API

| API | 用途 |
|-----|------|
| `FileSystem::mount(device, scratch)` | カードの共有参照を包む読み取り専用デバイスをマウント |
| `FileSystem::read_root` / `read_directory(dir, scratch, visitor)` | 一覧 |
| `DirectoryEntry::directory()` | サブフォルダに入るときの `Directory`（`Copy`） |
| `FileSystem::lookup_with_workspace(path, ...)` | 設定ファイルの位置を得る（E2） |
| `FileSystem::open_with_workspace` / `read` | 設定ファイルの読み込み |

ライブラリの書き込み API は使用しない（7.1 節）。

### 3.4 分かっている制約

- `DirectoryEntry` は**ファイル属性（読み取り専用、隠し、システム）を返さない**（4.3 節）
- エントリの位置（`primary`）は `pub(crate)` で取れない。イメージの特定には開始クラスタを使う（4.4 節）

---

## 4. 設計

### 4.1 カードの共有

[main.rs](../src/main.rs) の通常起動経路でカードを `StaticCell` に置く。`Shared` は embedded-sdmmc のブロック操作を委譲する。exFAT ライブラリには `ReadOnly` を渡し、`write_sector` は常にエラーを返す。カードの所有権はライブラリに渡さない。

### 4.2 ファイルシステムの判別

`Browser` の状態は `Volume::Unmounted`、`Fat`、`Exfat`。初回アクセスで MBR の第 1 エントリを確認する。タイプ 0x07 なら起動セクタの OEM 名 `EXFAT   `、セクタ長、FAT 数、領域の境界を検査し、ライブラリでマウントする。NTFS など OEM 名が一致しない場合は拒否する。他のタイプは embedded-sdmmc の `VolumeIdx(0)` を使う。カード再認識時には状態、パス、一覧をリセットする。

### 4.3 一覧（`refresh`）

- `read_directory` の visitor で、`DirectoryEntry` を `Entry` に変換する（`exfat_entry`）
- 表示名: `name_utf16()` を `char::decode_utf16` で変換し、ASCII 以外は `?`。64 バイトで切る
- FAT 版と同じく、一覧と自動挿入では拡張子を問わない。通常ファイルは対応する RAW サイズと 512 バイトだけを候補にする。512 バイトの場合は挿入時に末尾の `55 AA` を検証し、読み取り専用とする
- サイズ: `valid_length`。`valid_length != data_length` のファイル（途中まで書かれたもの）や 4GiB 以上のファイルは、一覧と自動挿入から除外する
- **隠すもの**: 属性が取れないので名前で判断する。`.` で始まる名前、`System Volume Information`、`$RECYCLE.BIN`。Windows は exFAT のカードにも `System Volume Information`（隠し + システム）を作るので、これがないとセレクターに出てしまう
- **読み取り専用属性**: 取れないので、exFAT では常に `read_only = false` とする。通常イメージを保護する場合は RO または RAM を選ぶ
- 並び順と上限（128 項目、深さ 8）は FAT16 / FAT32 と共通

### 4.4 フォルダとファイルの特定

- `DirKey` は FAT の 8.3 名または exFAT の `Directory` を保持する。大きな `Directory` はパスと選択情報だけに保持する。フォルダに入るときは親を再走査して対象のハンドルを得る。
- `EntryId::Fat` はディレクトリエントリのブロックとオフセット、`EntryId::Exfat` は開始クラスタと連続配置フラグを保持する。
- [設定](../src/config.rs) の `last_image` には元の名前を `v1:` 形式で保存する。表示上の `?` や 64 バイトへの短縮は保存パスに影響しない。自動挿入では一覧の上限を超えた項目も検索する。旧形式の 8.3 名の照合は FAT だけで行う。

### 4.5 イメージの挿入（`storage::fat`、`storage::image`）

ここは「セクタ一覧が取れれば共通の読み書きが使える」部分で、ライブラリに依存しない（ハードウェアにも依存しない）まま実装した。

`fat::read_layout`:

- MBR の第 1 エントリが 0x07 なら、そのパーティションの起動セクタを exFAT として読む（OEM 名 `EXFAT   `）。読むフィールドは次のとおり（オフセットは起動セクタ内）
  - 80: FatOffset、88: ClusterHeapOffset、92: ClusterCount
  - 108: BytesPerSectorShift（9 = 512 バイト以外は非対応）、109: SectorsPerClusterShift
  - 110: NumberOfFats（1 以外は TexFAT なので非対応）
- `FatLayout` の種類は `kind: FatKind { Fat16, Fat32, Exfat }`。`fat_start` = パーティション先頭 + FatOffset、`data_start` = パーティション先頭 + ClusterHeapOffset、`sectors_per_cluster` = 1 << SectorsPerClusterShift
- 起動領域のチェックサム（セクタ 11）は、マウントのときにライブラリが確かめるので、ここでは見ない

`fat::file_extents`  は連続配置フラグで処理を切り替える。

- **NoFatChain のとき**: FAT を見ない（exFAT では、この印のあるファイルの FAT の値は不定）。範囲（開始クラスタ + 必要なクラスタ数 ≤ ClusterCount + 2）を確かめて、範囲 1 つにする
- **FAT チェーンのとき**: exFAT の FAT は 1 エントリ 32 ビットで、FAT32 のような上位 4 ビットのマスクはない。終端は 0xFFFFFFFF、不良クラスタは 0xFFFFFFF7。範囲外を指したら壊れているとみなす

`ImageDisk::mount` / `read_file_head`:

- `EntryId::Exfat` なら、ディレクトリエントリを生で読む手順を飛ばし、`first_cluster` と `contiguous` をそのまま使う
- 以後の読み書き（`physical`、`read`、`write`）は変更なし

試験した SDXC のクラスタは 128 KiB（256 ブロック）。1.44 MB のイメージは 12 クラスタを使う。PC からコピーした 3 容量は各 1 範囲、交互に追記した 2 枚は各 12 範囲になった。範囲一覧の上限は 64 個。

### 4.6 作業領域とキャッシュ

`Exfat` に `Workspace` と 512 バイトの `Scratch` 用領域を保持する。これとは別に、CoreS3 の 40 MHz 読み出しでは [SPI2 の内蔵 RAM バッファ](../src/board/cores3/display.rs) を 512 バイト使う。PSRAM を送受信の両方に使った際に発生した FIFO エラーへの対策。20 MHz での再試行も残している。

## 5. 書き込みの範囲

通常モードでは既存ファイルのデータ領域に限って書き込む。FAT、割り当てビットマップ、ディレクトリエントリ、更新日時、VolumeDirty は変更しない。ValidDataLength と DataLength が異なるイメージは、未初期化の領域を生で読み出さないよう一覧と自動挿入から除外する。SD reader では PC がカード全体を管理する。

## 6. 設定ファイルの保存

ルートの `FLPDECK.CFG` を検索し、通常ファイルで有効長とファイルサイズが一致し、設定が収まる場合だけ上書きする。
余りは `#` と空白で埋め、最終ブロックは必要に応じて読み出してファイル末尾以降のバイトを保持する。

ファイルがない場合や小さすぎる場合は `Config not saved (exFAT)` を表示する。変更はメモリに反映し、次のカード読み込み時には保存済みの設定または既定値を使う。I/O エラー時の書き込みモード変更は取り消し、RAM の変更を保持する。

## 7. 空イメージの新規作成

### 7.1 exFAT で対象外にした理由

ライブラリには `create` と `append` があるので、コードの上では作れる。しかし 0.1.3 の書き込み経路には、このファームウェアで使うと困る問題がある（2026-12-03 にソースを読んで確認）。

1. **ファイルサイズが変わる。** 128 KiB クラスタのテスト用ボリュームに `append` で 1,474,560 バイトを書き込むと、ValidDataLength は 1,474,560、DataLength は 1,572,864 になった。対応サイズの RAW イメージとして扱えない。
2. **クラスタの初期化に時間がかかる。** 新しいクラスタ全体を同期的にゼロ埋めする。128 KiB なら 256 ブロックに及び、FAT16 / FAT32 の作成処理のように 4 KiB ごとに USB や UI へ処理を譲れない。
3. **同名ファイルを消すおそれがある。** `create` は既存ファイルを長さ 0 にする。一覧には件数制限やフィルターがあり、一覧だけでは名前の重複を判定できない。

自前でメタデータを書く場合は、エントリの組の作成（名前のハッシュ、チェックサム）、ビットマップ、空きエントリの検索、ディレクトリの拡張が必要になる。カードを壊す危険に見合わない。

### 7.2 代わりの方法

- 空イメージは PC で作るか、既存の空イメージをコピーする
- FAT16 / FAT32 のカードでは Files の「＋」で作れる
- ライブラリの書き込み経路が直ったら（DataLength の扱いと、クラスタを 0 で埋める処理を分けられるようになったら）見直す

---

## 8. 検証結果

| 環境 | 確認した範囲 |
|---|---|
| PC 上のテスト | 実カード先頭 64 MiB のコピーで連続・断片化イメージの全域読み書きと復元、設定の固定長保存、末尾の保全、`fsck.exfat -n`。設定なし・容量不足では書き込みを拒否 |
| Linux のテスト用ボリューム | `mkfs.exfat` でラベルあり・なし、起動領域のチェックサム異常。FAT16 / FAT32 で一覧、挿入、読み書き、設定保存、新規作成 |
| CoreS3・Linux | 3 容量の USB 読み出し、12 分割のイメージの全 11 境界で書き込み・読み戻し・復元。深さ 8、130 件の一覧、ブート署名の有無、日本語を含むパスと RO の再起動後の復元 |
| CoreS3・40 MHz 対策後 | 再初期化 50 回と起動時 10 回の全データ一致。CRC 不一致、SPI2 FIFO エラー、20 MHz への再試行はいずれも 0 回 |
| CoreS3・Windows | ユーザー環境で通常版が動作。容量別の結果やドライブ文字は未記録 |

## 9. 今後の確認候補

- CoreS3 起動中の exFAT と FAT32 のカード差し替え、差し替え後の「＋」の表示と作成操作。
- Windows や SD Card Formatter でのフォーマット条件別の検証。Windows を USB ホストにした動作確認とは別に扱う。
- 実機で書き込んだカードそのものを PC に戻して行う整合性検査。今回の `fsck.exfat` は PC 上のコピーに対する検査。
