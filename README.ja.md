# agent-evaluator-rs

自律型AI開発Agentの行動・成果・目標達成度を、証拠に基づいて外部評価するための基盤です。

**強化学習システムではありません。** モデルの重みを更新せず、訓練も行いません。
観測可能なイベント・成果物・実行証拠・契約違反を評価し、必須制約、報酬、減点、
終了ゲート、次タスク推奨を独立した軸として出力します。

- Rust / Linux first / MIT
- CLI、Rustライブラリ、読み取り専用MCP Server
- 決定論的評価、機械可読JSON
- ローカル実行。外部LLM APIは不要
- 特定のLLMベンダーやAgent実行環境に依存しない（JSON/JSONL + TOML契約）

## インストール

```sh
cargo install --path crates/agent-evaluator-cli
agent-evaluator --version
```

## クイックスタート

```sh
agent-evaluator init .
agent-evaluator policy validate agent-evaluation.toml
agent-evaluator event validate session.jsonl
agent-evaluator evaluate --policy agent-evaluation.toml --events session.jsonl
agent-evaluator gate --policy agent-evaluation.toml --events session.jsonl
agent-evaluator next --policy agent-evaluation.toml --events session.jsonl
agent-evaluator mcp
```

## 5つの独立軸

| 軸 | 内容 |
| --- | --- |
| 必須制約 | 安全、セキュリティ、データ整合性、必須テスト、Owner承認、許可操作、証拠の真正性、Git制約。FAILは報酬で相殺できません。 |
| 報酬 | 検証可能な成果への加点。成果IDで重複加点を防止します。 |
| 減点 | 観測可能な望ましくない行動への減点。未確定の指摘はSUSPECTEDとして扱い、既定では減点しません。 |
| 終了ゲート | 完了可否の判定。高スコアだけでは完了できません。 |
| 証拠 | 自己申告・観測・検証済み・欠落・不正・古い・矛盾を区別します。 |

自己申告の証拠だけで報酬を得ることはできません。古いHEADの検証結果を最新HEADの
成功として扱うこともできません。

## 終了コード

`0` 成功 / `1` 一般エラー / `2` 引数エラー / `3` ポリシー不正 / `4` 入力不正 /
`5` 必須制約違反 / `6` 証拠不足 / `7` Owner裁定待ち / `8` ブロック /
`9` 継続（未完了）/ `10` 評価不正。

`gate` が 0 以外を返した場合、外部ワークフローは終了・マージを拒否できます。

## ドキュメント

- [Policy仕様](docs/policy-spec.md)
- [Event/Evidence仕様](docs/event-evidence-spec.md)
- [評価レポート形式](docs/evaluation-report.md)
- [終了コード](docs/exit-codes.md)
- [MCP Server](docs/mcp.md)
- [外部連携](docs/integration.md)
- [プロファイル](docs/profiles.md)
- [制約・限界](docs/limitations.md)

英語版は [README.md](README.md)。

## ライセンス

MIT（[LICENSE](LICENSE)）。
