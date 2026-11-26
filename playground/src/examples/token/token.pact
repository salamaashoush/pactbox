(namespace (read-msg 'ns))

(define-keyset (+ (read-msg 'ns) ".token-admin") (read-keyset 'token-admin))

(module token GOVERNANCE
  @doc "A fungible token: accounts guarded by keysets, transfers under a managed capability."

  (defcap GOVERNANCE ()
    (enforce-keyset (+ (read-msg 'ns) ".token-admin")))

  (defschema account
    balance:decimal
    guard:guard)

  (deftable accounts:{account})

  (defcap DEBIT (sender:string)
    (enforce-guard (at 'guard (read accounts sender))))

  (defcap CREDIT (receiver:string) true)

  (defcap TRANSFER:bool (sender:string receiver:string amount:decimal)
    @managed amount TRANSFER-mgr
    (enforce (!= sender receiver) "sender and receiver must differ")
    (enforce (> amount 0.0) "amount must be positive")
    (compose-capability (DEBIT sender))
    (compose-capability (CREDIT receiver)))

  (defun TRANSFER-mgr:decimal (managed:decimal requested:decimal)
    (let ((left (- managed requested)))
      (enforce (>= left 0.0) (format "TRANSFER exceeded by {}" [(- requested managed)]))
      left))

  (defun create-account:string (name:string guard:guard)
    (insert accounts name { 'balance: 0.0, 'guard: guard }))

  (defun get-balance:decimal (name:string)
    (at 'balance (read accounts name)))

  (defun mint:string (name:string amount:decimal)
    (with-capability (GOVERNANCE)
      (with-capability (CREDIT name)
        (credit name amount))))

  (defun transfer:string (sender:string receiver:string amount:decimal)
    (with-capability (TRANSFER sender receiver amount)
      (debit sender amount)
      (credit receiver amount)))

  (defun debit:string (name:string amount:decimal)
    (require-capability (DEBIT name))
    (with-read accounts name { 'balance := balance }
      (enforce (<= amount balance) "insufficient funds")
      (update accounts name { 'balance: (- balance amount) })))

  (defun credit:string (name:string amount:decimal)
    (require-capability (CREDIT name))
    (with-read accounts name { 'balance := balance }
      (update accounts name { 'balance: (+ balance amount) })))
)

(if (read-msg 'upgrade) "upgraded" (create-table accounts))
