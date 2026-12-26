# Floppy Deck 開発引き継ぎ

CoreS3 のタッチ画面でイメージを交換する USB フロッピードライブ。
card-fdd の 1553da18711eca762c1ded45b9a42ab2a9c66f76 と当時の CoreS3 ホットモックから独立した。
Cardputer のキーボードと画面構成には依存しない。MIT ライセンスを継承。

## 起動とデータの流れ

- src/main.rs で電源、液晶、SD、タッチを初期化する。通常起動は Drive と ImageDisk を作り、設定を読んでから USB を開始する。既定の USB は UFI-CBI。開発用 CDC は dev-cdc ビルド限定。
- src/model.rs の Drive はタップに応じて Browser でフォルダを移動し、確認後に ImageDisk にイメージを挿入する。起動時の自動挿入も同じ物理ブロックマッピングを使う。Browser の可変借用は mount の前に解放する。
- USB タスクは SharedDisk を通じて同じ ImageDisk を読み書きする。セクタは FAT のクラスタチェーンから変換した SD 上の物理ブロックに直接アクセスする。イメージサイズは固定。
- PC の PREVENT は本体の操作をブロックしない。挿入・交換・排出・新規作成・SD reader への移行・Download は1回の確認、保護切替は直接操作。USB 転送中は確定した操作を Page::Waiting に保持し、完了後に実行する。待機中の Cancel で予約を取り消す。SD reader からの復帰も同様に転送完了を待ち、カード共有中は復帰の確認画面でデータ消失のリスクを伝える。
- ホストからの排出要求は転送終了後に反映する。読書きエラーやカードの識別情報の変化を検出するとイメージを外す。再認識は Files から行う。
- 新規イメージは 8 セクタずつ作成し、USB の転送中とアクセス直後は処理を譲る。中断や容量不足で残った未完成ファイルは自動削除しない。
- SD reader は再起動時に専用の処理に分岐し、ReaderDisk で SD 全体を SCSI-BOT として公開する。この起動ではローカル FAT を開かない。終了時に通常起動へ戻る。

## 画面と周辺機器

- src/ui.rs は 320×240 横向きで RGB565 のフレームバッファを使用する。画面とタッチ領域を同時に更新する。白＋水色で起動し、黒＋オレンジにも切り替えられる。テーマは再起動で戻る。
- src/board/cores3/display.rs で SPI2 を共有する。LCD 40 MHz、SD 初期化 400 kHz、SD 通常時 16 MHz。GPIO35 は LCD の D/C と SD の MISO を兼用し、LCD 送信中だけ出力にする。SPI トランザクション中や RefCell の借用中に await しない。液晶は12行ごとに実行権を譲る。
- USB の ACTIVITY から LBA を取り、トラック・ヘッド・セクタへ変換する。アクセス表示だけなら部分転送し、最後のアクセスから 500 ms で IDLE に戻す。
- AXP2101 の DLDO1 は両テーマともレジスタ 0x99 に十進数 22（2.7 V）。電池残量はゲージから取得する。SD 電源は ALDO4。
- 音源は src/sound/。AW88298 と I2S を 16 kHz、16 bit、ステレオで使用する。音量は 0〜3。Speed は USB の転送待ち時間を切り替える。

## 検証の範囲

Linux と CoreS3 で通常版の USB 認識を確認。診断版で SD 一覧、電池、タッチ IC とアンプの応答を確認した。
一時的な書き込み保護版で 1.44 MB イメージを挿入し、Linux の読み取りと表示更新ログを確認した。
PC 上の一時 FAT16 / FAT32 ディスクで作成・全セクタ比較・書き込み・保護・自動挿入・取り出しを確認した。
実 SD への書き込み、SD reader の転送、音の聴感、Windows での動作は未検証。

[実機確認手順](HARDWARE.md) · [CoreS3 ピン配置](https://docs.m5stack.com/en/core/CoreS3) · [M5Unified のスピーカー初期化](https://github.com/m5stack/M5Unified/blob/0.2.8/src/M5Unified.cpp)
