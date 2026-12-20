# macos-link

macos-link は Mac でサービスを動かしたまま、home-link からすべてのディスプレイを暗転・復帰させる常駐アプリです。暗転中にディスプレイを追加したり、解像度を変えたりすると、黒いウインドウを各画面に合わせて作り直します。

Mac の自動スリープ設定は変わりません。常時稼働が必要な場合は、macOS 側で設定してください。暗転中もキーボード入力は届くため、画面ロックの代わりには使えません。

## 動作要件

- macOS 11 以降の Mac（Apple シリコンまたは Intel）で、ユーザーがデスクトップにログインしていること
- PC 連携に対応した home-link に Mac から WebSocket で接続できること

## インストール

[GitHub Releases](https://github.com/miyabisun/macos-link/releases) から `macos-link-universal-apple-darwin` と同名の `.sha256` ファイルをダウンロードします。保存先のディレクトリで次のコマンドを実行し、照合に成功したらインストールします。

```sh
asset=macos-link-universal-apple-darwin
shasum -a 256 -c "$asset.sha256" &&
  sudo install -d /usr/local/bin &&
  sudo install -m 755 "$asset" /usr/local/bin/macos-link
/usr/local/bin/macos-link --version
```

配布バイナリにはアドホック署名を付けています。ソースからビルドする場合は、Xcode Command Line Tools と Rust を用意し、このリポジトリで `MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --locked` を実行します。生成先は `target/release/macos-link` です。

## 設定

`~/Library/Application Support/macos-link/` を作り、次の例を `config.yaml` として保存します。

```yaml
home_link:
  url: ws://home-link.example:5011/api/pcs/connect
  name: brain
```

- `url` のホスト名とポートを接続先に合わせます。`ws://` または `wss://` で始まる、空白を含まない URL を指定します。Mac 側で受信用ポートを開く必要はありません。
- `name` は home-link に表示する PC 名です。前後の空白を除いて 1〜100 文字で、他の PC と重複しない名前を指定します。数字だけの名前は引用符で囲んでください。

次のコマンドで設定を確認し、エラーがなければ起動します。

```sh
/usr/local/bin/macos-link --check-config && /usr/local/bin/macos-link
```

## 暗転と復帰

home-link 右上のメニューで「PC」を開き、設定した PC 名の「動作中」を押すと暗転します。「スリープ中」を押すと復帰します。

対応する音声出力は暗転時にミュートし、macos-link がミュートした場合だけ復帰時に解除します。解除に失敗した場合は次の復帰時に再試行します。

接続が切れても暗転は続き、自動で再接続します。状態は設定ファイルと同じ既定ディレクトリの `macos-link.db` に保存され、再起動後も引き継がれます。

手動で起動したアプリを終了するには、画面を復帰させてからターミナルで Ctrl+C を押してください。

## ログイン時に常駐させる

手動で起動したアプリを終了します。[LaunchAgent のテンプレート](launchd/local.macos-link.plist.example) を保存し、そのディレクトリで次を実行します。インストール先を変更した場合は、テンプレート内の実行ファイルの絶対パスを修正してください。

```sh
mkdir -p "$HOME/Library/LaunchAgents"
plist="$HOME/Library/LaunchAgents/local.macos-link.plist"
cp local.macos-link.plist.example "$plist"
launchctl bootstrap "gui/$(id -u)" "$plist"
```

ログイン時に起動し、終了すると自動で再起動します。設定を変更したら、次のコマンドで再起動します。

```sh
/usr/local/bin/macos-link --check-config &&
  launchctl kickstart -k "gui/$(id -u)/local.macos-link"
```

常駐を解除するには画面を復帰させてから次を実行します。

```sh
plist="$HOME/Library/LaunchAgents/local.macos-link.plist"
launchctl bootout "gui/$(id -u)" "$plist" && rm "$plist"
```

## CLI オプション

| オプション | 動作 |
| --- | --- |
| `--config <path>` | 設定ファイルを指定（環境変数 `MACOS_LINK_CONFIG`） |
| `--db <path>` | SQLite ファイルを指定（環境変数 `MACOS_LINK_DB`） |
| `--check-config` | 設定だけを検証し、正常なら 0、エラーなら 0 以外で終了 |
| `-V`, `--version` | バージョンを表示 |
| `-h`, `--help` | 使い方を表示 |

パスは CLI オプション、環境変数、既定値の順で優先します。

## ライセンス

[MIT License](LICENSE)
