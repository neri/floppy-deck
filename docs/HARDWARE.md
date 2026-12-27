# CoreS3 での確認

## 通常の使い方

1. MBR の最初のパーティションが FAT16 または FAT32 の microSD を使う。FLOPPY フォルダに 1,474,560 バイトのヘッダなし .img / .ima を置く。初めはコピーで試す。
2. Files からイメージを選び Insert で挿入する。PC が未挿入時に 0 B と表示する場合がある。表示は1ページ3件、フォルダ単位で最大128件。! は非対応のサイズ。+ New で空の FAT12 イメージを作成できる。
3. 画面で USB PC、トラック、READ / WRITE を確認する。ディスク名をタップするとブートセクタ情報が開く。R/W は書き込み可能、RO は書き込み保護。ファイル自体が読み取り専用なら保護は解除できない。
4. ディスクの挿入・交換、Eject、SD reader、Download の確認は各1回。書き込み保護はタップで切り替わる。PC の排出禁止要求による追加確認はない。USB 転送中は完了後に自動実行する。待機中は Cancel で取り消せる。PC 側の書き込みキャッシュは検知できないため、書き込み後は PC で安全に取り出してから交換するとデータ消失を防げる。
5. メニューでテーマ、音量、速度を変更する。音量、速度、書き込み保護、前回のイメージは SD のルートの FLPDECK.CFG に保存する。RO は USB からイメージへの書き込みを防ぐ。設定ファイルの更新は行われる。
6. SD reader は確認後に再起動し、パーティションテーブルを含むカード全体を PC に読み書き可能な状態で公開する。PC で安全に取り出してから Back → Restart で戻る。

**Boot Sector Image** は 512 バイトの `.img`、`.ima`、`.bin` を FLOPPY に置き、通常と同じ手順で挿入する。末尾が `55 AA` でない場合は挿入せず、交換前のディスクを維持する。BPB は不要。画面に BOOT と RO が表示され、PC からは書き込み禁止の 1.44 MB フロッピーとして見える。ゲームが保存領域を必要とする場合は、通常の 1.44 MB イメージの先頭に配置する。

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
ドライブ画面右上のメニューから Download → Reboot を選ぶ。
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
