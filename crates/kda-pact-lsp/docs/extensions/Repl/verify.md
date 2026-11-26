## verify

Use `verify` to prove the `@model` properties and invariants of the `module` you specify with an SMT solver.
The module must be loaded in the REPL session or present in its database, and the `z3` solver must be on your `PATH`.

Each property the solver disproves is printed with the counterexample that invalidates it, in the form `file:line:col:OutputFailure: message`, followed by a program trace of the counterexample.
A failed verification does not stop the script: the summary is the function's result.

### Basic syntax

To verify the properties and invariants of the `module` specified, use the following syntax:

```pact
(verify module)
```

To also write each solver query as an SMT-LIB2 script to the `pact-verify-<module>` directory, use the following syntax:

```pact
(verify module dump)
```

### Arguments

Use the following arguments when calling the `verify` function:

| Argument | Type | Description |
|----------|------|-------------|
| `module` | string | Specifies the name of the module to verify, including its namespace if it has one. |
| `dump` | bool | Specifies whether to write the solver queries to the `pact-verify-<module>` directory (optional). The default is `false`. |

### Return value

The `verify` function returns a string summarizing the result: `"Verification of <module> succeeded"` or `"Verification of <module> failed"`.
If the module does not exist, the `verify` function throws an error and ends execution.

### Examples

The following example demonstrates a `.repl` file with an `accounts` module whose `positive` function claims a property its code does not keep:

```pact
(module accounts GOV
  (defcap GOV () true)

  (defun abs-val:integer (x:integer)
    @model [(property (>= result 0))]
    (if (< x 0) (- 0 x) x))

  (defun positive:integer (x:integer)
    @model [(property (> result 0))]
    x)
)

(verify "accounts")
```

If you execute the code in the file by running `pact accounts.repl --trace`, you see the counterexample the solver found and the summary.
For example:

```bash
accounts.repl:0:0-10:1:Trace: Loaded module accounts, hash NIbXiUGso8Dwxj-Ptw1Lk4bPEEOJjratu2n5uyFj2W0
accounts.repl:12:0-12:19:Print: accounts.repl:9:22:OutputFailure: Invalidating model found in accounts.positive
accounts.repl:12:0-12:19:Print:   Program trace:
accounts.repl:12:0-12:19:Print:     entering function accounts.positive with argument
accounts.repl:12:0-12:19:Print:       x = 0
accounts.repl:12:0-12:19:Print: 
accounts.repl:12:0-12:19:Print:       returning with 0
accounts.repl:12:0-12:19:Trace: "Verification of accounts failed"
Load successful
```
