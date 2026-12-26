# CoreS3 での確認

## ビルド

ESP32-S3 用の esp ツールチェーン、espflash、Python 3 と pyserial が必要。
リポジトリのルートで実行する。通常の出力先は target/ 。作業ツリーの外へ出す場合は CARGO_TARGET_DIR を設定する。

```bash
source ~/export-esp.sh
export CARGO_TARGET_DIR="$HOME/.cache/floppy-deck/target"
cargo build --release --locked
cargo clippy --release --locked --all-features
```

## 書き込み

```bash
python3 -m serial.tools.list_ports -v
```

実機確認時の CoreS3 は DC:B4:D9:74:F8:D0。ポート名は変わるため一覧で照合する。
次の操作は指定した機器のファームウェアを上書きする。対象を確認してから実行する。

```bash
export ESPFLASH_PORT=/dev/ttyACM0
cargo run --release --locked
python3 tools/monitor.py --no-reset --seconds 15 "$ESPFLASH_PORT"
```

## 動作確認

1. 白＋水色で Floppy Deck と DOS622.IMG が表示され、トラック位置が変化する。
2. メニューで両テーマを往復する。長押しで操作が連続発火しないことを確認する。
3. R/W を RO に切り替える。疑似アクセスが READ のみになる。Eject をキャンセルし、次に確定する。
4. Files → TOOLS → + New → Create で作成し、ファイルを選び Insert する。
5. Pause access で IDLE に変わり、Run access で再開する。再起動で初期状態に戻る。
6. ログに CoreS3 mock running が出力され、touch I2C errors が増えないことを確認する。
