(namespace "{{namespace}}")

(module {{name}} GOVERNANCE
  @doc "Fungible token implementing fungible-v2 and fungible-xchain-v1 with admin minting, holder burning, and cross-chain transfers."

  (implements fungible-v2)
  (implements fungible-xchain-v1)

  ; --------------------------------------------------------------------------
  ; Constants

  (defconst PRECISION:integer 12
    @doc "Maximum allowed decimal precision for token amounts.")

  (defconst MINIMUM_PRECISION:integer 12
    @doc "Minimum allowed decimal precision for token transactions.")

  (defconst MINIMUM_ACCOUNT_LENGTH:integer 3
    @doc "Minimum account name length.")

  (defconst MAXIMUM_ACCOUNT_LENGTH:integer 256
    @doc "Maximum account name length.")

  (defconst VALID_CHAIN_IDS:[string] (map (int-to-str 10) (enumerate 0 19))
    @doc "Valid Chainweb chain ids.")

  (defconst SUPPLY_KEY:string "total"
    @doc "Singleton row key for total supply tracking on this chain.")

  ; --------------------------------------------------------------------------
  ; Schemas and Tables

  (defschema token-account
    @doc "An account's token balance and controlling guard."
    account:string
    balance:decimal
    guard:guard)

  (deftable accounts:{token-account})

  (defschema supply-row
    @doc "Tracks the circulating supply on this chain."
    total-supply:decimal)

  (deftable supply:{supply-row})

  (defschema account-summary
    @doc "Public holder summary returned by list-accounts."
    account:string
    balance:decimal)

  (defschema crosschain-schema
    @doc "Schema for yielded value in cross-chain transfers."
    receiver:string
    receiver-guard:guard
    amount:decimal
    source-chain:string)

  ; --------------------------------------------------------------------------
  ; Capabilities

  (defcap GOVERNANCE:bool ()
    @doc "Upgrading the module requires the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defcap MINTER:bool ()
    @doc "Minting new tokens requires the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defcap SUPPLY:bool ()
    @doc "Internal capability guarding total supply updates."
    true)

  (defcap DEBIT:bool (sender:string)
    @doc "Capability for debiting SENDER's balance."
    (enforce-guard (at 'guard (read accounts sender)))
    (enforce (!= sender "") "Valid sender required"))

  (defcap CREDIT:bool (receiver:string)
    @doc "Capability for crediting RECEIVER's balance."
    (enforce (!= receiver "") "Valid receiver required"))

  (defcap ROTATE:bool (account:string)
    @doc "Autonomously managed capability for rotating ACCOUNT's guard."
    @managed
    true)

  (defcap TRANSFER:bool (sender:string receiver:string amount:decimal)
    @doc "Managed capability sealing AMOUNT for transfer from SENDER to RECEIVER."
    @managed amount TRANSFER-mgr
    (enforce (!= sender receiver) "Sender cannot be the receiver")
    (enforce-unit amount)
    (enforce (> amount 0.0) "Transfer amount must be positive")
    (compose-capability (DEBIT sender))
    (compose-capability (CREDIT receiver)))

  (defun TRANSFER-mgr:decimal (managed:decimal requested:decimal)
    @doc "Manages TRANSFER amount linearly."
    (let ((newbal:decimal (- managed requested)))
      (enforce (>= newbal 0.0)
        (format "TRANSFER exceeded for balance {}" [managed]))
      newbal))

  (defcap TRANSFER_XCHAIN:bool (sender:string receiver:string amount:decimal target-chain:string)
    @doc "Managed capability sealing AMOUNT for cross-chain transfer to TARGET-CHAIN."
    @managed amount TRANSFER_XCHAIN-mgr
    (enforce-unit amount)
    (enforce (> amount 0.0) "Cross-chain transfers require a positive amount")
    (compose-capability (DEBIT sender)))

  (defun TRANSFER_XCHAIN-mgr:decimal (managed:decimal requested:decimal)
    @doc "Allows one-shot cross-chain transfer up to managed amount."
    (enforce (>= managed requested)
      (format "TRANSFER_XCHAIN exceeded for balance {}" [managed]))
    0.0)

  (defcap TRANSFER_XCHAIN_RECD:bool (sender:string receiver:string amount:decimal source-chain:string)
    @doc "Event emitted when a cross-chain transfer is redeemed."
    @event
    true)

  (defcap MINT:bool (account:string amount:decimal)
    @doc "Event emitted when AMOUNT tokens are minted to ACCOUNT."
    @event
    true)

  (defcap BURN:bool (account:string amount:decimal)
    @doc "Event and scoped capability for burning AMOUNT tokens from ACCOUNT."
    @event
    (enforce-unit amount)
    (enforce (> amount 0.0) "Burn amount must be positive")
    (compose-capability (DEBIT account)))

  ; --------------------------------------------------------------------------
  ; Utilities

  (defun precision:integer ()
    @doc "Return the maximum allowed decimal precision."
    PRECISION)

  (defun enforce-unit:bool (amount:decimal)
    @doc "Enforce minimum precision allowed for token transactions."
    (enforce
      (= (floor amount MINIMUM_PRECISION) amount)
      (format "Amount violates minimum precision: {}" [amount])))

  (defun validate-account:bool (account:string)
    @doc "Enforce account name charset and length rules."
    (enforce
      (is-charset CHARSET_LATIN1 account)
      (format "Account does not conform to latin1 charset: {}" [account]))
    (let ((len:integer (length account)))
      (enforce (>= len MINIMUM_ACCOUNT_LENGTH)
        (format "Account name is shorter than {} characters" [MINIMUM_ACCOUNT_LENGTH]))
      (enforce (<= len MAXIMUM_ACCOUNT_LENGTH)
        (format "Account name exceeds {} characters" [MAXIMUM_ACCOUNT_LENGTH]))))

  (defun check-reserved:string (account:string)
    @doc "Return the single-character reserved prefix if ACCOUNT uses one, else empty string."
    (let ((pfx:string (take 2 account)))
      (if (= ":" (take -1 pfx)) (take 1 pfx) "")))

  (defun enforce-reserved:bool (account:string guard:guard)
    @doc "Enforce reserved account name protocols (such as k: principals)."
    (if (validate-principal guard account)
      true
      (let ((r:string (check-reserved account)))
        (if (= r "")
          true
          (if (= r "k")
            (enforce false "Single-key account protocol violation")
            (enforce false (format "Reserved protocol guard violation: {}" [r])))))))

  (defun init-supply:string ()
    @doc "Initializes the supply row to 0.0 if it does not yet exist."
    (with-default-read supply SUPPLY_KEY
      { "total-supply": -1.0 }
      { "total-supply" := current }
      (if (= current -1.0)
        (insert supply SUPPLY_KEY { "total-supply": 0.0 })
        "Supply already initialized")))

  (defun adjust-supply:decimal (delta:decimal)
    @doc "Internal helper to adjust total supply by DELTA."
    (require-capability (SUPPLY))
    (with-default-read supply SUPPLY_KEY
      { "total-supply": 0.0 }
      { "total-supply" := current }
      (let ((next:decimal (+ current delta)))
        (enforce (>= next 0.0) "Total supply cannot be negative")
        (write supply SUPPLY_KEY { "total-supply": next })
        next)))

  (defun debit:string (account:string amount:decimal)
    @doc "Debit AMOUNT from ACCOUNT balance."
    (validate-account account)
    (enforce (> amount 0.0) "Debit amount must be positive")
    (enforce-unit amount)
    (require-capability (DEBIT account))
    (with-read accounts account
      { "balance" := balance }
      (enforce (<= amount balance) "Insufficient funds")
      (update accounts account { "balance": (- balance amount) })))

  (defun credit:string (account:string guard:guard amount:decimal)
    @doc "Credit AMOUNT to ACCOUNT balance, creating it if absent."
    (validate-account account)
    (enforce (> amount 0.0) "Credit amount must be positive")
    (enforce-unit amount)
    (require-capability (CREDIT account))
    (with-default-read accounts account
      { "balance": -1.0, "guard": guard }
      { "balance" := balance, "guard" := existing-guard }
      (enforce (= existing-guard guard) "Account guards do not match")
      (let ((is-new:bool
              (if (= balance -1.0)
                (enforce-reserved account guard)
                false)))
        (write accounts account
          { "account": account
          , "balance": (if is-new amount (+ balance amount))
          , "guard": existing-guard }))))

  ; --------------------------------------------------------------------------
  ; fungible-v2 Interface

  (defun create-account:string (account:string guard:guard)
    @doc "Create ACCOUNT with 0.0 balance controlled by GUARD."
    (validate-account account)
    (enforce-reserved account guard)
    (insert accounts account
      { "account": account
      , "balance": 0.0
      , "guard": guard }))

  (defun get-balance:decimal (account:string)
    @doc "Return ACCOUNT's token balance. Fails if ACCOUNT does not exist."
    (with-read accounts account
      { "balance" := balance }
      balance))

  (defun details:object{fungible-v2.account-details} (account:string)
    @doc "Return account details (account, balance, guard) for ACCOUNT."
    (with-read accounts account
      { "balance" := balance
      , "guard" := guard }
      { "account": account
      , "balance": balance
      , "guard": guard }))

  (defun rotate:string (account:string new-guard:guard)
    @doc "Rotate the controlling guard for ACCOUNT."
    (with-capability (ROTATE account)
      (enforce (or (not (is-principal account))
                   (validate-principal new-guard account))
        "It is unsafe for principal accounts to rotate their guard")
      (with-read accounts account
        { "guard" := old-guard }
        (enforce-guard old-guard)
        (update accounts account { "guard": new-guard }))))

  (defun transfer:string (sender:string receiver:string amount:decimal)
    @doc "Transfer AMOUNT tokens from SENDER to an existing RECEIVER account."
    (enforce (!= sender receiver) "Sender cannot be the receiver")
    (validate-account sender)
    (validate-account receiver)
    (enforce (> amount 0.0) "Transfer amount must be positive")
    (enforce-unit amount)
    (with-capability (TRANSFER sender receiver amount)
      (debit sender amount)
      (with-read accounts receiver
        { "guard" := receiver-guard }
        (credit receiver receiver-guard amount))))

  (defun transfer-create:string
    ( sender:string
      receiver:string
      receiver-guard:guard
      amount:decimal )
    @doc "Transfer AMOUNT tokens from SENDER to RECEIVER, creating RECEIVER with RECEIVER-GUARD if needed."
    (enforce (!= sender receiver) "Sender cannot be the receiver")
    (validate-account sender)
    (validate-account receiver)
    (enforce (> amount 0.0) "Transfer amount must be positive")
    (enforce-unit amount)
    (with-capability (TRANSFER sender receiver amount)
      (debit sender amount)
      (credit receiver receiver-guard amount)))

  (defpact transfer-crosschain:string
    ( sender:string
      receiver:string
      receiver-guard:guard
      target-chain:string
      amount:decimal )
    @doc "Two-step cross-chain transfer of AMOUNT tokens from SENDER to RECEIVER on TARGET-CHAIN."

    (step
      (with-capability (TRANSFER_XCHAIN sender receiver amount target-chain)
        (validate-account sender)
        (validate-account receiver)
        (enforce (!= "" target-chain) "Empty target chain")
        (enforce (!= (at 'chain-id (chain-data)) target-chain)
          "Cannot run cross-chain transfers to the same chain")
        (enforce (> amount 0.0) "Transfer quantity must be positive")
        (enforce-unit amount)
        (enforce (contains target-chain VALID_CHAIN_IDS)
          "Target chain is not a valid chainweb chain id")
        (debit sender amount)
        (with-capability (SUPPLY)
          (adjust-supply (- amount)))
        (emit-event (TRANSFER sender "" amount))
        (let
          ((crosschain-details:object{crosschain-schema}
            { "receiver": receiver
            , "receiver-guard": receiver-guard
            , "amount": amount
            , "source-chain": (at 'chain-id (chain-data)) }))
          (yield crosschain-details target-chain))))

    (step
      (resume
        { "receiver" := receiver
        , "receiver-guard" := receiver-guard
        , "amount" := amount
        , "source-chain" := source-chain }
        (emit-event (TRANSFER "" receiver amount))
        (emit-event (TRANSFER_XCHAIN_RECD "" receiver amount source-chain))
        (with-capability (SUPPLY)
          (adjust-supply amount))
        (with-capability (CREDIT receiver)
          (credit receiver receiver-guard amount)))))

  ; --------------------------------------------------------------------------
  ; Minting, Burning, and Queries

  (defun mint:string (account:string guard:guard amount:decimal)
    @doc "Mint AMOUNT new tokens to ACCOUNT (creating it with GUARD if absent). Requires MINTER."
    (validate-account account)
    (enforce (> amount 0.0) "Mint amount must be positive")
    (enforce-unit amount)
    (with-capability (MINTER)
      (with-capability (SUPPLY)
        (adjust-supply amount))
      (emit-event (MINT account amount))
      (emit-event (TRANSFER "" account amount))
      (with-capability (CREDIT account)
        (credit account guard amount))))

  (defun burn:string (account:string amount:decimal)
    @doc "Burn AMOUNT tokens from ACCOUNT, reducing total supply."
    (validate-account account)
    (enforce (> amount 0.0) "Burn amount must be positive")
    (enforce-unit amount)
    (with-capability (BURN account amount)
      (with-capability (SUPPLY)
        (adjust-supply (- amount)))
      (emit-event (TRANSFER account "" amount))
      (debit account amount)))

  (defun total-supply:decimal ()
    @doc "Return the total token supply on this chain."
    (with-default-read supply SUPPLY_KEY
      { "total-supply": 0.0 }
      { "total-supply" := total }
      total))

  (defun list-accounts:[object{account-summary}] ()
    @doc "List all token accounts and their balances on this chain. Call with /local."
    (map
      (lambda (row:object{token-account})
        { "account": (at 'account row)
        , "balance": (at 'balance row) })
      (select accounts (constantly true))))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  [ (create-table accounts)
    (create-table supply)
    (init-supply) ])
