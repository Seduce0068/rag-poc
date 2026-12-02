# rag_poc 詳細ドキュメント索引

> **注意**: 本文書以下は旧 Python 実装の設計・実測資料のアーカイブである。
> 現行 CLI の仕様は [README.md](../README.md) と `ragcore/src/` を正とする。

## この索引の目的

`rag_poc/` の入口は [README.md](../README.md) である。本文書は詳細ドキュメントへの
入口をまとめ、各文書の `description` と用途を列挙する。

## 文書一覧

### [docs/explanation.md](explanation.md)

- `description`: ローカル RAG 検証 PoC の構成・ハイブリッド検索・モデル比較の設計理由と既知の制限を、README の各章を根拠に説明する。
- 用途: なぜこの構成かを知る背景ドキュメント。Ruri での再現手順、qwen2.5:7b のモデル比較実験（5.38 秒の比較注意含む）、別ドメインベンチマーク（AGPL-3.0-or-later の出典明記、rerank 7.17 秒含む）を収録する。

### [docs/reference.md](reference.md)

- `description`: rag_poc の検索モード、CLI オプション、hits スキーマ、全環境変数（既定値・単位）、埋め込み単価、評価成果物一覧と代表的な実測値を集約した参照ドキュメント
- 用途: 設定値、CLI オプション／hits スキーマ、qrels 3 種類の使い分け、評価指標の計算定義（gain / discount / IDCG / 照合規則）、比較表の指標定義と注記、埋め込み単価、成果物一覧、代表的な実測値を引くためのリファレンス。

### [docs/design-generalization.md](design-generalization.md)

- `description`: rag_poc（Rust 製 RAG CLI ragcore）を他コーパス・他プロバイダへ広げ、導入と運用を軽くし、機能を足すための段階的な設計提案。
- 用途: 今後の拡張（プロバイダ切替、設定の簡素化、機能追加）を検討するときの設計判断と段階分けを引く。

## 入口へのリンク

- [rag_poc/README.md](../README.md#ドキュメント) — セットアップ・使い方・検索モードの入口。「ドキュメント」節から本文書へのリンクを配置済み。
- [CONTRIBUTING.md](../CONTRIBUTING.md) — 検証ループ・コミット規約・author 匿名化手順。
- [SECURITY.md](../SECURITY.md) — 脆弱性の報告先と対応方針。
- README のリンク先 [Ruri での再現手順](explanation.md#ruri-での再現手順) — explanation.md の該当見出しへ接続している。
