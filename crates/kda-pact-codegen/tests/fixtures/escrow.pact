(module escrow GOVERNANCE
  "Holds amounts between two parties until both agree."

  (defcap GOVERNANCE () true)

  (defschema deal
    @doc "One escrowed deal."
    buyer:string
    seller:string
    amount:decimal
    units:integer
    deadline:time
    open:bool
    guard:guard
    tags:[string]
    notes:object
    token:module{fungible-v2})

  (deftable deals:{deal})

  (defconst FEE:decimal 0.25)
  (defconst MAX-UNITS 1000)
  (defconst NAME "escrow")
  (defconst STRICT true)

  (defcap DEPOSIT:bool (buyer:string amount:decimal)
    @managed amount DEPOSIT-mgr
    true)

  (defun DEPOSIT-mgr:decimal (managed:decimal requested:decimal)
    (- managed requested))

  (defcap SETTLED (id:string amount:decimal)
    @event
    true)

  (defun open-deal:string
    ( id:string
      buyer:string
      seller:string
      amount:decimal
      units:integer
      deadline:time
      guard:guard
      tags:[string]
      notes:object
      token:module{fungible-v2} )
    @doc "Opens a deal and returns its id."
    (insert deals id
      { 'buyer: buyer, 'seller: seller, 'amount: amount, 'units: units
      , 'deadline: deadline, 'open: true, 'guard: guard, 'tags: tags
      , 'notes: notes, 'token: token })
    id)

  (defun get-deal:object{deal} (id:string)
    (read deals id))

  (defun echo-units:integer (units:integer) units)

  (defun total (amounts:[decimal])
    (fold (+) 0.0 amounts))

  (defpact settle:string (id:string amount:decimal)
    @doc "Settles a deal across two steps; the first can be undone."
    (step-with-rollback
      (with-capability (SETTLED id amount) id)
      (format "rolled back {}" [id]))
    (step id))
)
