(namespace "{{namespace}}")

(module {{name}} GOVERNANCE
  @doc "M-of-N DAO treasury holding real KDA behind a per-vault capability guard. Owners propose payouts, collect M approvals, and execute transfers on-chain."

  (defcap GOVERNANCE ()
    @doc "Upgrading the module requires the project's admin keyset."
    (enforce-keyset "{{namespace}}.admin"))

  (defconst MAX-ID-LENGTH:integer 64
    @doc "Maximum character length for vault and proposal IDs.")

  (defconst MAX-NAME-LENGTH:integer 80
    @doc "Maximum character length for vault names.")

  (defconst MAX-DESCRIPTION-LENGTH:integer 240
    @doc "Maximum character length for proposal descriptions.")

  (defschema vault
    @doc "A multi-signature treasury vault requiring THRESHOLD approvals from OWNERS."
    id:string
    name:string
    owners:[string]
    threshold:integer
    proposal-count:integer)

  (defschema owner-guard
    @doc "Stores an owner's guard for a given vault."
    vault-id:string
    account:string
    guard:guard)

  (defschema proposal
    @doc "A proposed KDA payout from VAULT-ID to RECIPIENT."
    id:string
    vault-id:string
    proposer:string
    recipient:string
    recipient-guard:guard
    amount:decimal
    description:string
    approvals:[string]
    executed:bool)

  (deftable vaults:{vault})
  (deftable owner-guards:{owner-guard})
  (deftable proposals:{proposal})

  (defcap TREASURY_VAULT:bool (vault-id:string)
    @doc "Internal capability protecting the KDA coin account for VAULT-ID."
    true)

  (defcap OWNER_AUTH:bool (vault-id:string owner:string)
    @doc "Authorizes an owner of VAULT-ID by enforcing their stored guard."
    (with-read vaults vault-id { 'owners := owners }
      (enforce (contains owner owners) (format "{} is not an owner of vault {}" [owner vault-id])))
    (with-read owner-guards (owner-key vault-id owner) { 'guard := g }
      (enforce-guard g)))

  (defcap VAULT_CREATED:bool (vault-id:string name:string owners:[string] threshold:integer)
    @doc "Emitted when a new multi-sig treasury vault is created."
    @event
    true)

  (defcap DEPOSITED:bool (vault-id:string from:string amount:decimal)
    @doc "Emitted when KDA is deposited into a vault."
    @event
    true)

  (defcap PROPOSED:bool (vault-id:string proposal-id:string proposer:string recipient:string amount:decimal)
    @doc "Emitted when an owner submits a new payout proposal."
    @event
    true)

  (defcap APPROVED:bool (vault-id:string proposal-id:string owner:string approval-count:integer)
    @doc "Emitted when an owner approves a proposal."
    @event
    true)

  (defcap REVOKED:bool (vault-id:string proposal-id:string owner:string approval-count:integer)
    @doc "Emitted when an owner revokes their approval from a proposal."
    @event
    true)

  (defcap EXECUTED:bool (vault-id:string proposal-id:string executor:string recipient:string amount:decimal)
    @doc "Emitted when a proposal reaches threshold and transfers KDA."
    @event
    true)

  (defun owner-key:string (vault-id:string account:string)
    @doc "Composite table key for an owner guard row. Vault IDs forbid ':', preventing collisions."
    (format "{}:{}" [vault-id account]))

  (defun vault-guard:guard (vault-id:string)
    @doc "Capability guard protecting VAULT-ID's coin account."
    (create-capability-guard (TREASURY_VAULT vault-id)))

  (defun vault-account:string (vault-id:string)
    @doc "Deterministic coin principal holding KDA for VAULT-ID."
    (create-principal (vault-guard vault-id)))

  (defun enforce-valid-id:bool (id:string label:string)
    @doc "Checks that an ID is non-empty, bounded, and contains no colon."
    (enforce (> (length id) 0) (format "{} cannot be empty" [label]))
    (enforce (<= (length id) MAX-ID-LENGTH)
      (format "{} has at most {} characters" [label MAX-ID-LENGTH]))
    (enforce (not (contains ":" id)) (format "{} cannot contain ':'" [label])))

  (defun enforce-account-guard:bool (account:string guard:guard)
    @doc "Enforces that ACCOUNT is non-empty and matches GUARD when it is a principal account."
    (enforce (> (length account) 0) "Account cannot be empty")
    (if (validate-principal guard account)
      true
      (enforce (not (contains ":" account))
        (format "Account {} does not match guard" [account]))))

  (defun create-vault:string
    ( vault-id:string
      name:string
      owners:[string]
      guards:[guard]
      threshold:integer )
    @doc "Creates a new M-of-N DAO treasury vault and initializes its KDA account."
    (enforce-valid-id vault-id "Vault ID")
    (enforce (> (length name) 0) "Vault name cannot be empty")
    (enforce (<= (length name) MAX-NAME-LENGTH)
      (format "Vault name has at most {} characters" [MAX-NAME-LENGTH]))
    (let ((owner-count (length owners)))
      (enforce (> owner-count 0) "Vault needs at least one owner")
      (enforce (= owner-count (length guards)) "Owners and guards lists must match in length")
      (enforce (= (length (distinct owners)) owner-count) "Duplicate owners are not allowed")
      (enforce (>= threshold 1) "Threshold must be at least 1")
      (enforce (<= threshold owner-count) "Threshold cannot exceed owner count"))
    (zip
      (lambda (acct:string g:guard)
        (enforce-account-guard acct g)
        (insert owner-guards (owner-key vault-id acct)
          { 'vault-id: vault-id
          , 'account: acct
          , 'guard: g }))
      owners
      guards)
    (insert vaults vault-id
      { 'id: vault-id
      , 'name: name
      , 'owners: owners
      , 'threshold: threshold
      , 'proposal-count: 0 })
    (coin.create-account (vault-account vault-id) (vault-guard vault-id))
    (emit-event (VAULT_CREATED vault-id name owners threshold))
    vault-id)

  (defun deposit:decimal (vault-id:string from:string amount:decimal)
    @doc "Deposits AMOUNT KDA from FROM into VAULT-ID's treasury account and returns the new KDA balance."
    (read vaults vault-id)
    (enforce (> amount 0.0) "Deposit amount must be positive")
    (let ((acct (vault-account vault-id)))
      (coin.transfer from acct amount)
      (emit-event (DEPOSITED vault-id from amount))
      (coin.get-balance acct)))

  (defun propose:string
    ( vault-id:string
      proposal-id:string
      proposer:string
      recipient:string
      recipient-guard:guard
      amount:decimal
      description:string )
    @doc "Submits a payout proposal for VAULT-ID with PROPOSER's initial approval counted."
    (enforce-valid-id proposal-id "Proposal ID")
    (enforce (> amount 0.0) "Payout amount must be positive")
    (enforce (> (length description) 0) "Proposal description cannot be empty")
    (enforce (<= (length description) MAX-DESCRIPTION-LENGTH)
      (format "Description has at most {} characters" [MAX-DESCRIPTION-LENGTH]))
    (enforce-account-guard recipient recipient-guard)
    (with-read vaults vault-id { 'proposal-count := count }
      (with-capability (OWNER_AUTH vault-id proposer)
        (insert proposals proposal-id
          { 'id: proposal-id
          , 'vault-id: vault-id
          , 'proposer: proposer
          , 'recipient: recipient
          , 'recipient-guard: recipient-guard
          , 'amount: amount
          , 'description: description
          , 'approvals: [proposer]
          , 'executed: false })
        (update vaults vault-id { 'proposal-count: (+ count 1) })
        (emit-event (PROPOSED vault-id proposal-id proposer recipient amount))
        proposal-id)))

  (defun approve:integer (proposal-id:string owner:string)
    @doc "Records OWNER's approval for PROPOSAL-ID and returns the updated approval count."
    (with-read proposals proposal-id
      { 'vault-id := vault-id
      , 'approvals := approvals
      , 'executed := executed }
      (enforce (not executed) "Proposal already executed")
      (enforce (not (contains owner approvals)) "Owner already approved this proposal")
      (with-capability (OWNER_AUTH vault-id owner)
        (let ((next (+ approvals [owner])))
          (update proposals proposal-id { 'approvals: next })
          (emit-event (APPROVED vault-id proposal-id owner (length next)))
          (length next)))))

  (defun revoke:integer (proposal-id:string owner:string)
    @doc "Revokes OWNER's approval from PROPOSAL-ID and returns the updated approval count."
    (with-read proposals proposal-id
      { 'vault-id := vault-id
      , 'approvals := approvals
      , 'executed := executed }
      (enforce (not executed) "Proposal already executed")
      (enforce (contains owner approvals) "Owner has not approved this proposal")
      (with-capability (OWNER_AUTH vault-id owner)
        (let ((next (filter (!= owner) approvals)))
          (update proposals proposal-id { 'approvals: next })
          (emit-event (REVOKED vault-id proposal-id owner (length next)))
          (length next)))))

  (defun execute:string (proposal-id:string executor:string)
    @doc "Executes PROPOSAL-ID once approvals meet the vault threshold, transferring KDA from the vault to RECIPIENT."
    (with-read proposals proposal-id
      { 'vault-id := vault-id
      , 'recipient := recipient
      , 'recipient-guard := recipient-guard
      , 'amount := amount
      , 'approvals := approvals
      , 'executed := executed }
      (with-read vaults vault-id { 'threshold := threshold }
        (enforce (not executed) "Proposal already executed")
        (enforce (>= (length approvals) threshold)
          (format "Insufficient approvals: {}/{}" [(length approvals) threshold]))
        (with-capability (OWNER_AUTH vault-id executor)
          (update proposals proposal-id { 'executed: true })
          (let ((acct (vault-account vault-id)))
            (with-capability (TREASURY_VAULT vault-id)
              (install-capability (coin.TRANSFER acct recipient amount))
              (coin.transfer-create acct recipient recipient-guard amount))
            (emit-event (EXECUTED vault-id proposal-id executor recipient amount))
            proposal-id)))))

  (defun get-vault:object{vault} (vault-id:string)
    @doc "Returns vault metadata for VAULT-ID."
    (read vaults vault-id))

  (defun get-proposal:object{proposal} (proposal-id:string)
    @doc "Returns proposal details for PROPOSAL-ID."
    (read proposals proposal-id))

  (defun list-vaults:[object{vault}] ()
    @doc "Lists all created treasury vaults. Call via /local."
    (select vaults (constantly true)))

  (defun list-proposals:[object{proposal}] (vault-id:string)
    @doc "Lists all proposals belonging to VAULT-ID. Call via /local."
    (select proposals (where 'vault-id (= vault-id))))

  (defun vault-balance:decimal (vault-id:string)
    @doc "Returns the current KDA balance held by VAULT-ID."
    (coin.get-balance (vault-account vault-id)))
)

(if (read-msg "upgrade")
  "Upgraded {{name}}"
  [ (create-table vaults)
    (create-table owner-guards)
    (create-table proposals) ])
