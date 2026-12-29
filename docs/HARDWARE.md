# CoreS3 での確認

## 通常の使い方

1. MBR の最初のパーティションが FAT16 または FAT32 の microSD を使う。FLOPPY フォルダにヘッダなしの RAW イメージを置く。拡張子は自由で、拡張子なしでも使える。対応サイズは 720 KB（737,280 バイト）、PC-98 1.25 MB（1,261,568 バイト）、1.44 MB（1,474,560 バイト）。初めはコピーで試す。
2. Files からイメージを選び Insert で挿入する。PC が未挿入時に 0 B と表示する場合がある。表示は1ページ3件、フォルダ単位で最大128件。対応サイズと 512 バイト以外のファイルは表示されない。+ New で容量を選び、空の FAT12 イメージ（`NEW001.IMG` など）を作成できる。
3. 画面上部の USB アイコンの右に、PC と通信可能なら緑のチェック、未接続・認識待ち・USB 休止中なら灰色の × が表示される。ディスクへのアクセスは下部の READ / WRITE に表示する。ディスク名をタップするとブートセクタ情報が開く。R/W は書き込み可能、RO は書き込み保護。ファイル自体が読み取り専用なら保護は解除できない。
4. ディスクの挿入・交換、Eject、SD reader、Download の確認は各1回。書き込み保護はタップで切り替わる。PC の排出禁止要求による追加確認はない。USB 転送中は完了後に自動実行する。待機中は Cancel で取り消せる。PC 側の書き込みキャッシュは検知できないため、書き込み後は PC で安全に取り出してから交換するとデータ消失を防げる。
5. メニューでテーマ、音量、速度を変更する。音量、速度、書き込み保護、前回のイメージは SD のルートの FLPDECK.CFG に保存する。RO は USB からイメージへの書き込みを防ぐ。設定ファイルの更新は行われる。
6. SD reader は確認後に再起動し、パーティションテーブルを含むカード全体を PC に読み書き可能な状態で公開する。PC で安全に取り出してから Back → Restart で戻る。

**同じサイズの別のファイルも候補に表示される。** R/W では PC からの書き込みが原本に反映される。FLOPPY にはイメージだけを置き、形式が不明な場合は RO で確認する。ヘッダ付き形式や圧縮形式を RAW に変換する機能はない。

### 3モードの確認

Files → New で各形式を作成し、順に挿入する。Linux で `lsblk -b -o NAME,MODEL,SIZE,LOG-SEC` を実行し、容量と論理セクタ長を確認する。720 KB と 1.44 MB は 512 バイト、PC-98 1.25 MB は 1,024 バイト。PC-98 用のヘッダ付きイメージや 1,228,800 バイトの 2HC は対象外。PC 側での認識は OS とドライバーにも依存する。

### 既定の書き込みモード

Menu 左上の Default ボタンに現在の設定を表示する。タップして RAM（一時書き込み）、RO（読み取り専用）、R/W（SD に保存）から選ぶ。
設定は USB 転送の終了後に適用し、同じ SD でディスク交換・再起動後も維持する。RAM に変更がある場合は Discard で破棄を確認する。
ドライブ画面からの切り替えも同じ設定を更新する。未挿入でも設定できる。読み取り専用ファイルと Boot Sector Image は設定にかかわらず読み取り専用。
左上の矢印で選択画面からメニューへ、メニューからドライブ画面へ戻る。

### RAM モード

通常イメージを挿入し、R/W または RO を約 0.8 秒長押しして「RAM only」を選ぶ。
紫の「RAM ONLY」が出ている間、PC の書き込みは PSRAM にだけ反映される。
最初の書き込みでファイル名に「*」が付く。設定の保存や新規ファイルの作成は通常どおり SD に反映される。
設定は SD の FLPDECK.CFG に `ram_mode=1` として保存する。同じ SD では交換・排出・再起動後も有効。
全体をキャッシュできない場合、読み取り専用ファイル、Boot Sector Image では RAM モードを維持して読み取り専用になる。

RAM をタップして「Discard」を選ぶと原本に戻り、元の R/W または RO が復帰する。未挿入・読み取り専用のときも RAM → Turn off で解除できる。
本体での交換・排出時にも破棄を確認する。PC からの排出、再起動、SD の取り外しでは確認なしで変更が消える。
PC 側の保留書き込みが通常モードに持ち越されないよう、切り替え前に PC でディスクをアンマウントする。

### その他の機能

**Boot Sector Image** は 512 バイトのファイル（拡張子不問）を FLOPPY に置き、通常と同じ手順で挿入する。末尾が `55 AA` でない場合は挿入せず、交換前のディスクを維持する。BPB は不要。画面に BOOT と RO が表示され、PC からは書き込み禁止の 1.44 MB フロッピーとして見える。ゲームが保存領域を必要とする場合は、通常の 1.44 MB イメージの先頭に配置する。

**SD reader はメンテナンス用の補助機能です。** イメージを数枚追加したり、`FLPDECK.CFG` を編集したりするときに使えます。CoreS3 の ESP32-S3 は [USB Full Speed](https://docs.espressif.com/projects/esp-iot-solution/en/latest/usb/usb_overview/usb_otg.html) が上限です。12 Mbps はバスの理論値で、実際のファイル転送速度はさらに低くなります。一般的な USB カードリーダーより転送が遅く、日常的な利用には向きません。普段の作業や大量のファイル転送には専用のカードリーダーをお使いください。

設定の既定値は image_dir=/FLOPPY、auto_mount=1、usb_mode=ufi-cbi。
USB の設定変更は再起動後に反映する。ufi-bot と scsi も選べる。開発用 VID/PID は通常 1209:0001、SD reader 1209:0002。Windows で標準のフロッピードライバーが自動で選択される保証はない。

## ビルドと書き込み

ESP32-S3 用の esp ツールチェーン、espflash、Python 3 と pyserial を使用する。

```bash
source ~/export-esp.sh
cargo build --release --locked
cargo clippy --release --locked --all-features -- -D warnings
```

通常版は PSRAM 全キャッシュと SD へのライトスルーが有効。キャッシュなしで比較する場合は
`cargo build --release --locked --no-default-features` を使う。
通常版は USB をストレージに使うためシリアルポートが消える。
ドライブ画面右上のメニューを開き、右下の Download → Reboot を選ぶ。
液晶が DOWNLOAD MODE に切り替わったら、USB を接続したまま PC で書き込む。
この画面は再起動直前に表示され、書き込み中も変化しない。移行の完了は PC 側で Espressif のシリアルポートが現れたことを確認する。
起動できない場合は CoreS3 の RESET 長押しでダウンロードモードに入る。
ポートを確認してから次を実行する。確認機のシリアル番号は DC:B4:D9:74:F8:D0。
書き込み先のファームウェアが上書きされる。

```bash
python3 -m serial.tools.list_ports -v
export ESPFLASH_PORT=/dev/ttyACM0
cargo run --release --locked
```

tools/flash.sh が espflash の後に FORCE_DOWNLOAD_BOOT を解除し、通常起動に戻す。
診断時は cargo run に --features dev-cdc を追加する。
診断版は python3 tools/monitor.py --no-reset --seconds 10 でログを取得できる。
CDC の status は状態表示、download は再書き込みモード、reboot は通常再起動。再起動コマンドは転送中やファイル作成中には送らない。
