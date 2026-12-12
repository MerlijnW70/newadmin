# AI eval cases

The golden set for the four AI pipelines: extraction, chat, bank reconciliation and quote drafting.
`cargo test -p evals` and `server eval` replay these cases offline. Replay never calls
the API.

## Layout

- `extraction/`, `chat/`, `bank/` and `quote/` each hold one JSON file per case. The folder must
  match the case `kind`.
- `fixtures/` holds the files that the cases read: invoice PDFs, a receipt PNG and CAMT.053
  bank statements. All of their content is fictional.

## Case format

| Field | Meaning |
|---|---|
| `id` | A unique name, for example `chat-nl-add-line`. |
| `kind` | `extraction`, `chat`, `bank` or `quote`. |
| `locale` | `nl` or `en`. It becomes the organization's and the user's locale. |
| `setup.organization` | `name` (used for signup) and an optional `profile` (the `org.update_profile` input). |
| `setup.steps` | Write tools that run in order through the normal commands, for example `clients.create`. A step with `"as": "bakery"` binds the id of its output to the key `bakery`. |
| `input` | Extraction: a fixture file name. Chat: the user's message. Bank: a statement fixture file name. Quote: `{ "client": "{{key}}", "request": "..." }`, which runs the draft-quote command for that client. |
| `expected` | A list of `{ "tool": ..., "input_subset": { ... } }`, or the string `"no_proposal"`. |
| `rationale_contains` | Optional. Text that the proposal's rationale must contain. |
| `recorded` | The model responses in order, as `MessagesResponse` JSON: `content`, `stop_reason` and `usage`. |

### References

Ids are generated on every run, so a case refers to them as `{{key}}`. Such a reference
can appear anywhere in a string in the setup inputs, the chat input, `expected` and
`recorded`. Before a step runs or a response is replayed, the runner replaces it with the
id. These keys exist:

- every `as` key of a setup step;
- `<key>_line1`, `<key>_line2`, ...: the line ids of a keyed setup step whose output is a
  document, by line position;
- `inbox`: the uploaded extraction fixture;
- `statement`, and `tx1`, `tx2`, ...: the imported statement and its transactions, by
  position.

An unknown key fails the case.

### Comparison

All proposals created in the case are put together, in order. Their steps must match
`expected` one by one: the same tool, and every field of `input_subset` equal to the same
top-level field of the step input. Fields that are not listed are ignored. `no_proposal`
passes only when no proposal was created. A replay that runs out of responses fails the
case, and so does a replay that does not use all of its responses.

### Dates

Cases fix their own dates, such as `issue_date` and `paid_on`, and keep them in the past.
Expected subsets never contain a value that depends on today.

## Adding a case

1. Pick the folder for the kind and a new `id`. Copy a similar case.
2. Use only fictional data: `@example.com` addresses, KvK `12345678`, and the IBANs
   `BE68539007547034`, `DE89370400440532013000` or `FR1420041010050500013M02606`. Use no
   real company names.
3. Describe the setup, the input and the expected steps.
4. Write the `recorded` responses by hand, or record them live (see below).
5. Run `cargo test -p evals` or `server eval`.

## Refreshing recordings (owner only)

```
APP_ANTHROPIC_API_KEY=... server eval --live --record
```

`--live` sends the fictional case data to the API, using `APP_AI_MODEL` for chat and
bank and the configured extraction models. `--model <id>` uses one model for all of them.
`--record` writes the new responses back into these case files, with ids written as their
`{{key}}`. Check the diff and the results before committing. `--out <file>` writes the
JSON report.

Live runs cost money. They are never part of CI or the gate, and tests never write into
this folder.
