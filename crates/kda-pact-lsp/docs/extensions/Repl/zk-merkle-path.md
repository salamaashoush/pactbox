## zk-merkle-path

Compute a Merkle inclusion witness path from a contract Merkle tree for a given leaf.

### Basic syntax

```pact
(zk-merkle-path module field leaf)
(zk-merkle-path module field leaf index)
```

### Arguments

| Argument | Type | Description |
| --- | --- | --- |
| `module` | string | Deployed module name. |
| `field` | string | Merkle tree ledger field name. |
| `leaf` | any | Leaf value to prove membership for. |
| `index` | integer | Optional explicit leaf index. |
