(module escrow GOVERNANCE
  @doc "A two-step sale as a defpact: the buyer pays into escrow, then the seller delivers or the sale is refunded."

  (defcap GOVERNANCE () true)

  (defschema sale
    buyer:string
    seller:string
    price:decimal
    state:string)

  (deftable sales:{sale})

  (defcap ESCROW () true)

  (defun escrow-guard:guard ()
    (create-capability-guard (ESCROW)))

  (defpact purchase (id:string buyer:string seller:string price:decimal)
    (step-with-rollback
      (insert sales id
        { 'buyer: buyer, 'seller: seller, 'price: price, 'state: "paid" })
      (update sales id { 'state: "refunded" }))
    (step
      (update sales id { 'state: "delivered" })))

  (defun state-of:string (id:string)
    (at 'state (read sales id)))
)

(create-table sales)
