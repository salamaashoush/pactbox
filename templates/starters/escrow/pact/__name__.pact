(namespace "{{namespace}}")

(module {{name}} GOVERNANCE
  @doc "Two-step KDA escrow using a Pact defpact and a module capability-guarded coin vault. Step 0 locks buyer KDA in the vault; step 1 releases funds to the seller; rolling back step 0 after the deadline refunds the buyer."

  (defcap GOVERNANCE ()
    @doc "Upgrading the module requires the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defconst STATUS_OPEN:string "open"
    @doc "Escrow is funded and awaiting release or post-deadline refund.")

  (defconst STATUS_RELEASED:string "released"
    @doc "Escrow funds were released to the seller.")

  (defconst STATUS_REFUNDED:string "refunded"
    @doc "Escrow timed out and funds were returned to the buyer.")

  (defconst MAX_MEMO_LENGTH:integer 160
    @doc "Maximum length of an escrow memo, in characters.")

  (defschema escrow-record
    @doc "Persistent state of an escrow trade keyed by its defpact id."
    pact-id:string
    buyer:string
    buyer-guard:guard
    seller:string
    seller-guard:guard
    amount:decimal
    memo:string
    deadline:time
    status:string)

  (deftable escrows:{escrow-record})

  (defcap ESCROW_VAULT ()
    @doc "Internal capability guarding the module's coin vault account."
    true)

  (defcap BUYER_AUTH:bool (escrow-id:string)
    @doc "Authorizes the buyer of escrow ESCROW-ID to release or refund funds."
    (enforce-guard (at 'buyer-guard (read escrows escrow-id))))

  (defcap ESCROW_OPENED:bool
    (escrow-id:string buyer:string seller:string amount:decimal deadline:time)
    @doc "Emitted when a buyer opens and funds a new escrow."
    @event
    true)

  (defcap ESCROW_RELEASED:bool
    (escrow-id:string buyer:string seller:string amount:decimal)
    @doc "Emitted when escrowed KDA is released to the seller."
    @event
    true)

  (defcap ESCROW_REFUNDED:bool
    (escrow-id:string buyer:string amount:decimal)
    @doc "Emitted when an expired escrow is rolled back and refunded to the buyer."
    @event
    true)

  (defun vault-guard:guard ()
    @doc "Capability guard controlling the module's escrow vault in coin."
    (create-capability-guard (ESCROW_VAULT)))

  (defun vault-account:string ()
    @doc "Principal account in coin where active escrow funds are held."
    (create-principal (vault-guard)))

  (defpact trade:string
    ( buyer:string
      buyer-guard:guard
      seller:string
      seller-guard:guard
      amount:decimal
      memo:string
      deadline:time )
    @doc "Two-step KDA escrow. Step 0 locks AMOUNT from BUYER into the module vault; step 1 releases to SELLER; rolling back step 0 after DEADLINE refunds BUYER."

    (step-with-rollback
      (let ((pid (pact-id))
            (vault (vault-account)))
        (enforce (> amount 0.0) "Escrow amount must be positive")
        (enforce (!= buyer seller) "Buyer and seller must be different accounts")
        (enforce (<= (length memo) MAX_MEMO_LENGTH)
          (format "Memo has at most {} characters" [MAX_MEMO_LENGTH]))
        (enforce (validate-principal buyer-guard buyer)
          "Buyer account must match buyer-guard principal")
        (enforce (validate-principal seller-guard seller)
          "Seller account must match seller-guard principal")
        (enforce (> deadline (at 'block-time (chain-data)))
          "Deadline must be in the future")
        (coin.transfer-create buyer vault (vault-guard) amount)
        (insert escrows pid
          { 'pact-id: pid
          , 'buyer: buyer
          , 'buyer-guard: buyer-guard
          , 'seller: seller
          , 'seller-guard: seller-guard
          , 'amount: amount
          , 'memo: memo
          , 'deadline: deadline
          , 'status: STATUS_OPEN })
        (emit-event (ESCROW_OPENED pid buyer seller amount deadline))
        pid)

      ;; Rollback step 0: buyer refunds once the deadline has passed.
      (let ((pid (pact-id))
            (vault (vault-account)))
        (with-read escrows pid
          { 'buyer := stored-buyer
          , 'amount := stored-amount
          , 'deadline := stored-deadline
          , 'status := status }
          (enforce (= status STATUS_OPEN) "Escrow is not open")
          (enforce (>= (at 'block-time (chain-data)) stored-deadline)
            "Cannot refund before deadline")
          (with-capability (BUYER_AUTH pid)
            (with-capability (ESCROW_VAULT)
              (install-capability (coin.TRANSFER vault stored-buyer stored-amount))
              (coin.transfer vault stored-buyer stored-amount))
            (update escrows pid { 'status: STATUS_REFUNDED })
            (emit-event (ESCROW_REFUNDED pid stored-buyer stored-amount))
            pid))))

    ;; Step 1: buyer approves delivery and releases KDA to the seller.
    (step
      (let ((pid (pact-id))
            (vault (vault-account)))
        (with-read escrows pid
          { 'buyer := stored-buyer
          , 'seller := stored-seller
          , 'seller-guard := stored-seller-guard
          , 'amount := stored-amount
          , 'status := status }
          (enforce (= status STATUS_OPEN) "Escrow is not open")
          (with-capability (BUYER_AUTH pid)
            (with-capability (ESCROW_VAULT)
              (install-capability (coin.TRANSFER vault stored-seller stored-amount))
              (coin.transfer-create vault stored-seller stored-seller-guard stored-amount))
            (update escrows pid { 'status: STATUS_RELEASED })
            (emit-event (ESCROW_RELEASED pid stored-buyer stored-seller stored-amount))
            pid)))))

  (defun get-escrow:object{escrow-record} (escrow-id:string)
    @doc "Reads a single escrow by defpact id. Call via /local."
    (read escrows escrow-id))

  (defun list-escrows:[object{escrow-record}] ()
    @doc "Lists all escrow records. Call via /local."
    (select escrows (constantly true)))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  (create-table escrows))
