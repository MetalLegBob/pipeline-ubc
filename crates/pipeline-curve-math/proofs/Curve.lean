/-!
# The bonding curve's maths

Machine-checked proofs about `src/lib.rs`, for every possible input. The program quotes and
trades with this code. The definitions follow the Rust line by line, with `Nat` for the
integers, `% M` where a value is cast to `u64`, and `none` where the Rust returns `None` or
an overflow would abort the transaction. No dependencies: check with `lean Curve.lean`,
which prints nothing but the axioms used.
-/

namespace BondingCurve

/-- `2^64` and `2^128`: a `u64` is a number below the first, a `u128` below the second. -/
abbrev M : Nat := 2 ^ 64
abbrev W : Nat := 2 ^ 128
/-- `BPS`, 100%. -/
notation "BPS" => (10000 : Nat)

/-- Linear arithmetic, after looking through structure fields if needed. -/
macro "arith" : tactic => `(tactic| first | omega | (simp only; omega))

/-! ## Rounded division -/

/-- `div_ceil`. -/
def ceilDiv (n d : Nat) : Nat := n / d + if n % d > 0 then 1 else 0

/-- `ceilDiv n d` is the least number whose `d`-fold covers `n`. -/
theorem ceilDiv_covers (n d : Nat) (hd : 0 < d) : n ≤ ceilDiv n d * d := by
  have h := Nat.div_add_mod n d
  have hm := Nat.mod_lt n hd
  unfold ceilDiv
  rw [Nat.add_mul, Nat.mul_comm (n / d)]
  split <;> omega

theorem ceilDiv_least (n d z : Nat) (hd : 0 < d) (h : n ≤ z * d) : ceilDiv n d ≤ z := by
  unfold ceilDiv
  split
  · have : n / d < z := by
      rw [Nat.div_lt_iff_lt_mul hd]
      apply Nat.lt_of_le_of_ne h
      intro e
      have : n % d = 0 := by rw [e]; exact Nat.mul_mod_left z d
      omega
    omega
  · exact Nat.div_le_of_le_mul (by rw [Nat.mul_comm]; exact h)

/-! ## Fees -/

/-- `fee`. -/
def fee (amount bps : Nat) : Option Nat :=
  if bps ≥ BPS then none else some (ceilDiv (amount * bps) BPS)

/-- What is left of `gross` after the fee. -/
def net (gross bps : Nat) : Nat := gross - ceilDiv (gross * bps) BPS

/-- `gross` leaves at least `n` exactly when `gross × (1 − bps)` covers it. -/
theorem net_ge_iff (gross bps n : Nat) (hb : bps < BPS) :
    n ≤ net gross bps ↔ n * BPS ≤ gross * (BPS - bps) := by
  have hc := ceilDiv_covers (gross * bps) BPS (by decide)
  have hle : ceilDiv (gross * bps) BPS ≤ gross :=
    ceilDiv_least _ _ _ (by decide) (Nat.mul_le_mul_left _ (Nat.le_of_lt hb))
  have hs : gross * (BPS - bps) = gross * BPS - gross * bps := Nat.mul_sub ..
  have hm : gross * bps ≤ gross * BPS := Nat.mul_le_mul_left _ (Nat.le_of_lt hb)
  unfold net
  constructor
  · intro h
    omega
  · intro h
    have : ceilDiv (gross * bps) BPS ≤ gross - n := by
      apply ceilDiv_least _ _ _ (by decide)
      rw [Nat.sub_mul]
      omega
    have : n ≤ gross := by
      apply Nat.le_of_mul_le_mul_right (c := 10000) _ (by decide)
      omega
    omega

/-- The loop of `gross_for_net`, allowed `fuel` steps. -/
def climb (n bps : Nat) : Nat → Nat → Option Nat
  | 0, _ => none
  | fuel + 1, gross =>
    match fee gross bps with
    | none => none
    | some f =>
      if gross - f < n then
        if gross + 1 < M then climb n bps fuel (gross + 1) else none
      else some gross

/-- `gross_for_net`. The loop checks at most twice; `grossForNet_exact` holds only because
two steps are always enough. -/
def grossForNet (n bps : Nat) : Option Nat :=
  if bps ≥ BPS then none
  else
    let estimate := ceilDiv (n * BPS) (BPS - bps)
    if estimate < M then climb n bps 2 (estimate - 1) else none

/-- `gross_for_net` is `n / (1 − bps)` rounded up, refused only when that isn't a `u64`. -/
theorem grossForNet_exact (n bps : Nat) (hb : bps < BPS) :
    grossForNet n bps =
      if ceilDiv (n * BPS) (BPS - bps) < M then some (ceilDiv (n * BPS) (BPS - bps)) else none := by
  have hd : 0 < BPS - bps := by omega
  have covers := ceilDiv_covers (n * BPS) (BPS - bps) hd
  have least := fun z => ceilDiv_least (n * BPS) (BPS - bps) z hd
  unfold grossForNet
  rw [ite_eq_right (by omega)]
  simp only
  generalize ceilDiv (n * BPS) (BPS - bps) = e at *
  by_cases he : e < M
  · rw [ite_eq_left he, ite_eq_left he]
    have enough : n ≤ net e bps := (net_ge_iff e bps n hb).mpr covers
    cases e with
    | zero =>
      have : net 0 bps = 0 := by simp [net]
      have hn : n = 0 := by omega
      subst hn
      simp [climb, fee, Nat.not_le.mpr hb]
    | succ g =>
      have short : net g bps < n := by
        apply Nat.lt_of_not_le
        intro h
        have := least g ((net_ge_iff g bps n hb).mp h)
        omega
      unfold net at enough short
      have h1 : fee g bps = some (ceilDiv (g * bps) BPS) := by
        unfold fee; rw [ite_eq_right (by omega)]
      have h2 : fee (g + 1) bps = some (ceilDiv ((g + 1) * bps) BPS) := by
        unfold fee; rw [ite_eq_right (by omega)]
      rw [Nat.add_sub_cancel]
      unfold climb
      rw [h1]
      simp only
      rw [ite_eq_left short, ite_eq_left he]
      unfold climb
      rw [h2]
      simp only
      rw [ite_eq_right (by omega)]
  · rw [ite_eq_right he, ite_eq_right he]

/-- It leaves exactly `n`, and nothing smaller leaves that much. -/
theorem grossForNet_spec {n bps g : Nat} (h : grossForNet n bps = some g) :
    bps < BPS ∧ g < M ∧ net g bps = n ∧ ∀ z, n ≤ net z bps → g ≤ z := by
  by_cases hb : bps < BPS
  · have hd : 0 < BPS - bps := by omega
    rw [grossForNet_exact n bps hb] at h
    split at h
    · rename_i hM
      have e := Option.some.inj h
      clear h
      have covers := ceilDiv_covers (n * BPS) (BPS - bps) hd
      have least : ∀ z, n ≤ net z bps → ceilDiv (n * BPS) (BPS - bps) ≤ z := fun z hz =>
        ceilDiv_least _ _ z hd ((net_ge_iff z bps n hb).mp hz)
      rw [e] at hM covers least
      refine ⟨hb, hM, ?_, least⟩
      have ge := (net_ge_iff _ bps n hb).mpr covers
      apply Nat.le_antisymm _ ge
      apply Nat.le_of_not_lt
      intro more
      -- One unit less would also have left `n`.
      have h1 := (net_ge_iff _ bps (n + 1) hb).mp more
      have almost : n * BPS ≤ (g - 1) * (BPS - bps) := by
        have e1 : (g - 1) * (BPS - bps) = g * (BPS - bps) - 1 * (BPS - bps) := Nat.sub_mul ..
        have e2 : (n + 1) * BPS = n * BPS + 1 * BPS := Nat.add_mul ..
        rw [e1, Nat.one_mul]
        rw [e2, Nat.one_mul] at h1
        clear covers least ge e1 e2
        generalize g * (BPS - bps) = x at *
        generalize n * BPS = y at *
        omega
      have h2 := least (g - 1) ((net_ge_iff _ bps n hb).mpr almost)
      have : 0 < g := by
        apply Nat.pos_of_ne_zero
        intro e
        rw [e, Nat.zero_mul] at h1
        omega
      omega
    · cases h
  · unfold grossForNet at h
    rw [ite_eq_left (by omega)] at h
    cases h

/-! ## Trades -/

/-- `Curve`: the shape fixed at launch, and the position. -/
structure Curve where
  virtualQuote : Nat
  virtualTokens : Nat
  curveTokens : Nat
  threshold : Nat
  sold : Nat
  raised : Nat

/-- `Fill`. -/
structure Fill where
  amountIn : Nat
  amountOut : Nat
  fee : Nat
  after : Curve

/-- `virtual_reserves`. -/
def Curve.vq (c : Curve) : Nat := c.virtualQuote + c.raised
def Curve.vt (c : Curve) : Nat := c.virtualTokens - c.sold

/-- `buy_fill`. -/
def Curve.buyFill (c : Curve) (gross n tokens : Nat) : Fill :=
  ⟨gross, tokens, gross - n, { c with sold := c.sold + tokens, raised := c.raised + n }⟩

/-- `sell_fill`. -/
def Curve.sellFill (c : Curve) (tokens gross out : Nat) : Fill :=
  ⟨tokens, out, gross - out, { c with sold := c.sold - tokens, raised := c.raised - gross }⟩

/-- `buy_exact_in`. -/
def Curve.buyExactIn (c : Curve) (gross bps : Nat) : Option Fill :=
  if c.threshold < c.raised ∨ c.curveTokens < c.sold then none
  else
    let remaining := c.threshold - c.raised
    let left := c.curveTokens - c.sold
    if gross = 0 ∨ remaining = 0 ∨ left = 0 then none
    else
      match fee gross bps with
      | none => none
      | some f =>
        if gross - f ≥ remaining then
          match grossForNet remaining bps with
          | none => none
          | some kept => some (c.buyFill kept remaining left)
        else
          let out := min (c.vt * (gross - f) / (c.vq + (gross - f)) % M) (left - 1)
          if out = 0 then none else some (c.buyFill gross (gross - f) out)

/-- `buy_exact_out`. -/
def Curve.buyExactOut (c : Curve) (tokens bps : Nat) : Option Fill :=
  if c.threshold < c.raised ∨ c.curveTokens < c.sold then none
  else
    let remaining := c.threshold - c.raised
    let left := c.curveTokens - c.sold
    if tokens = 0 ∨ remaining = 0 ∨ tokens > left then none
    else if tokens ≠ left ∧ c.vq * tokens ≥ W then none
    else
      let n :=
        if tokens = left then remaining
        else min (ceilDiv (c.vq * tokens) (c.vt - tokens)) remaining % M
      match grossForNet n bps with
      | none => none
      | some gross => some (c.buyFill gross n tokens)

/-- `sell_exact_in`. -/
def Curve.sellExactIn (c : Curve) (tokens bps : Nat) : Option Fill :=
  if tokens = 0 ∨ tokens > c.sold ∨ c.raised ≥ c.threshold then none
  else if c.vq * tokens ≥ W then none
  else
    let gross := min (c.vq * tokens / (c.vt + tokens) % M) c.raised
    match fee gross bps with
    | none => none
    | some f => if gross ≤ f then none else some (c.sellFill tokens gross (gross - f))

/-- `sell_exact_out`. -/
def Curve.sellExactOut (c : Curve) (quote bps : Nat) : Option Fill :=
  if quote = 0 ∨ c.raised ≥ c.threshold then none
  else
    match grossForNet quote bps with
    | none => none
    | some gross =>
      if gross > c.raised ∨ gross ≥ c.vq then none
      else
        let tokens := ceilDiv (c.vt * gross) (c.vq - gross)
        if tokens ≥ M ∨ tokens > c.sold then none
        else some (c.sellFill tokens gross quote)

/-- A curve the program can hold. `solveSplit_curve` shows every launch starts as one. -/
structure Curve.Valid (c : Curve) : Prop where
  quote : 0 < c.virtualQuote
  tokens : c.curveTokens < c.virtualTokens
  fits : c.virtualTokens < M ∧ c.threshold < M
  sold : c.sold ≤ c.curveTokens
  raised : c.raised ≤ c.threshold

/-- The same launch at another position. -/
def SameShape (c d : Curve) : Prop :=
  d.virtualQuote = c.virtualQuote ∧ d.virtualTokens = c.virtualTokens ∧
    d.curveTokens = c.curveTokens ∧ d.threshold = c.threshold

/-- What every trade does to the curve: it needs an open curve and keeps it valid, and the
product of the virtual reserves doesn't fall unless the trade completes the curve. -/
structure Step (c d : Curve) : Prop where
  shape : SameShape c d
  valid : d.Valid
  wasOpen : c.raised < c.threshold
  product : c.vq * c.vt ≤ d.vq * d.vt ∨ d.raised = d.threshold

/-- What a buy does: exact books in both tokens, and the fee is the rate's, rounded up. -/
structure Buy (c : Curve) (bps : Nat) (f : Fill) : Prop where
  step : Step c f.after
  gets : 0 < f.amountOut
  sold : f.after.sold = c.sold + f.amountOut
  raised : c.raised + f.amountIn = f.after.raised + f.fee
  fee : f.fee = ceilDiv (f.amountIn * bps) BPS

/-- What a sell does. Here the fee comes out of what the curve pays. -/
structure Sell (c : Curve) (bps : Nat) (f : Fill) : Prop where
  step : Step c f.after
  gets : 0 < f.amountOut
  sold : f.after.sold + f.amountIn = c.sold
  raised : f.after.raised + f.amountOut + f.fee = c.raised
  fee : f.fee = ceilDiv ((f.amountOut + f.fee) * bps) BPS

/-- Taking `y` of `b` for `x` of `a`, when `x` pays for `y` at the price afterwards. -/
theorem product_core (a b x y : Nat) (hy : y ≤ b) (h : a * y ≤ x * (b - y)) :
    a * b ≤ (a + x) * (b - y) := by
  obtain ⟨k, rfl⟩ := Nat.exists_eq_add_of_le hy
  rw [Nat.add_sub_cancel_left] at *
  rw [Nat.mul_add, Nat.add_mul]
  omega

/-- `b·x / (a + x)`, rounded down, is such a `y`. -/
theorem quotient_covers (a b x y : Nat) (h : y ≤ b * x / (a + x)) (hy : y ≤ b) :
    a * y ≤ x * (b - y) := by
  have h1 : y * (a + x) ≤ b * x :=
    Nat.le_trans (Nat.mul_le_mul_right _ h) (Nat.div_mul_le_self _ _)
  obtain ⟨k, rfl⟩ := Nat.exists_eq_add_of_le hy
  rw [Nat.add_sub_cancel_left]
  rw [Nat.mul_add, Nat.add_mul] at h1
  rw [Nat.mul_comm a, Nat.mul_comm x]
  omega

theorem fee_inv {a bps f : Nat} (h : fee a bps = some f) :
    bps < BPS ∧ f = ceilDiv (a * bps) BPS ∧ f ≤ a := by
  unfold fee at h
  split at h
  · cases h
  · cases h
    exact ⟨by omega, rfl,
      ceilDiv_least _ _ _ (by decide) (Nat.mul_le_mul_left _ (by omega))⟩

/-- `gross_for_net`'s answer: its fee is the difference. -/
theorem gross_fee {n bps g : Nat} (h : grossForNet n bps = some g) :
    n ≤ g ∧ g - n = ceilDiv (g * bps) BPS := by
  obtain ⟨hb, _, he, _⟩ := grossForNet_spec h
  have : ceilDiv (g * bps) BPS ≤ g :=
    ceilDiv_least _ _ _ (by decide) (Nat.mul_le_mul_left _ (by omega))
  unfold net at he
  omega

/-- **Exact-in buys.** They keep at most the input offered, and one that reaches the
threshold stops exactly there with every remaining token sold. -/
theorem buyExactIn_sound {c : Curve} (v : c.Valid) {gross bps : Nat} {f : Fill}
    (h : c.buyExactIn gross bps = some f) :
    Buy c bps f ∧ f.amountIn ≤ gross ∧
      (f.after.raised = c.threshold → f.after.sold = c.curveTokens) := by
  obtain ⟨v1, v2, ⟨v3, v4⟩, v5, v6⟩ := v
  unfold Curve.buyExactIn at h
  split at h
  · cases h
  simp only at h
  split at h
  · cases h
  split at h
  · cases h
  rename_i fee' ef
  obtain ⟨hb, hf, hle⟩ := fee_inv ef
  split at h
  · split at h
    · cases h
    rename_i kept ek
    obtain ⟨_, _, _, least⟩ := grossForNet_spec ek
    obtain ⟨g1, g2⟩ := gross_fee ek
    have := least gross (by unfold net; omega)
    cases h
    simp only [Curve.buyFill]
    refine ⟨⟨⟨⟨rfl, rfl, rfl, rfl⟩, ⟨v1, v2, ⟨v3, v4⟩, ?_, ?_⟩, ?_, Or.inr ?_⟩, ?_, rfl, ?_, g2⟩,
      this, ?_⟩ <;> arith
  · generalize ho : min (c.vt * (gross - fee') / (c.vq + (gross - fee')) % M)
      (c.curveTokens - c.sold - 1) = out at h
    split at h
    · cases h
    cases h
    have hq : out ≤ c.vt * (gross - fee') / (c.vq + (gross - fee')) := by
      have := Nat.mod_le (c.vt * (gross - fee') / (c.vq + (gross - fee'))) M
      omega
    have hvq : 0 < c.vq := by unfold Curve.vq; omega
    have hvt : out ≤ c.vt := by unfold Curve.vt; omega
    have prod := product_core c.vq c.vt (gross - fee') out hvt
      (quotient_covers _ _ _ _ hq hvt)
    simp only [Curve.buyFill]
    refine ⟨⟨⟨⟨rfl, rfl, rfl, rfl⟩, ⟨v1, v2, ⟨v3, v4⟩, ?_, ?_⟩, ?_, Or.inl ?_⟩, ?_, rfl, ?_, ?_⟩,
      Nat.le_refl _, ?_⟩
    · arith
    · arith
    · omega
    · have e1 : c.virtualQuote + (c.raised + (gross - fee')) = c.vq + (gross - fee') := by
        unfold Curve.vq; omega
      have e2 : c.virtualTokens - (c.sold + out) = c.vt - out := by unfold Curve.vt; omega
      simp only [Curve.vq, Curve.vt] at prod e1 e2 ⊢
      rw [e1, e2]
      exact prod
    · arith
    · arith
    · simp only; rw [← hf]; omega
    · arith

/-- **Exact-out buys** pay out exactly the tokens asked for. -/
theorem buyExactOut_sound {c : Curve} (v : c.Valid) {tokens bps : Nat} {f : Fill}
    (h : c.buyExactOut tokens bps = some f) : Buy c bps f ∧ f.amountOut = tokens := by
  obtain ⟨v1, v2, ⟨v3, v4⟩, v5, v6⟩ := v
  unfold Curve.buyExactOut at h
  split at h
  · cases h
  simp only at h
  split at h
  · cases h
  split at h
  · cases h
  generalize hn : (if tokens = c.curveTokens - c.sold then c.threshold - c.raised
    else min (ceilDiv (c.vq * tokens) (c.vt - tokens)) (c.threshold - c.raised) % M) = n at h
  split at h
  · cases h
  rename_i gross eg
  obtain ⟨g1, g2⟩ := gross_fee eg
  cases h
  have hnle : n ≤ c.threshold - c.raised ∧ (n = c.threshold - c.raised ∨
      c.vq * tokens ≤ n * (c.vt - tokens)) := by
    split at hn
    · omega
    · have hpos : 0 < c.vt - tokens := by unfold Curve.vt; omega
      have := ceilDiv_covers (c.vq * tokens) (c.vt - tokens) hpos
      generalize ceilDiv (c.vq * tokens) (c.vt - tokens) = needed at *
      rw [Nat.mod_eq_of_lt (by omega)] at hn
      by_cases hc : needed ≤ c.threshold - c.raised
      · have : n = needed := by omega
        subst this
        exact ⟨hc, Or.inr (by assumption)⟩
      · omega
  simp only [Curve.buyFill]
  refine ⟨⟨⟨⟨rfl, rfl, rfl, rfl⟩, ⟨v1, v2, ⟨v3, v4⟩, ?_, ?_⟩, ?_, ?_⟩, ?_, rfl, ?_, g2⟩, trivial⟩
  · arith
  · arith
  · omega
  · rcases hnle.2 with e | pays
    · right; arith
    · left
      have hvt : tokens ≤ c.vt := by unfold Curve.vt; omega
      have prod := product_core c.vq c.vt n tokens hvt pays
      have e1 : c.virtualQuote + (c.raised + n) = c.vq + n := by unfold Curve.vq; omega
      have e2 : c.virtualTokens - (c.sold + tokens) = c.vt - tokens := by
        unfold Curve.vt; omega
      simp only [Curve.vq, Curve.vt] at prod e1 e2 ⊢
      rw [e1, e2]
      exact prod
  · arith
  · arith

/-- The product after a sell, from what the sell pays. -/
theorem sell_product {c : Curve} (v : c.Valid) {tokens gross : Nat} (ht : tokens ≤ c.sold)
    (hg : gross ≤ c.raised) (pays : c.vt * gross ≤ tokens * (c.vq - gross)) :
    c.vq * c.vt ≤
      (c.virtualQuote + (c.raised - gross)) * (c.virtualTokens - (c.sold - tokens)) := by
  have hq : gross ≤ c.vq := by unfold Curve.vq; omega
  have prod := product_core c.vt c.vq tokens gross hq pays
  have e1 : c.virtualQuote + (c.raised - gross) = c.vq - gross := by unfold Curve.vq; omega
  have e2 : c.virtualTokens - (c.sold - tokens) = c.vt + tokens := by
    have := v.sold; have := v.tokens
    unfold Curve.vt; omega
  rw [e1, e2, Nat.mul_comm, Nat.mul_comm (c.vq - gross)]
  exact prod

/-- **Exact-in sells** take exactly the tokens offered and never pay out more than was
raised. -/
theorem sellExactIn_sound {c : Curve} (v : c.Valid) {tokens bps : Nat} {f : Fill}
    (h : c.sellExactIn tokens bps = some f) : Sell c bps f ∧ f.amountIn = tokens := by
  have ⟨v1, v2, ⟨v3, v4⟩, v5, v6⟩ := v
  unfold Curve.sellExactIn at h
  split at h
  · cases h
  split at h
  · cases h
  simp only at h
  generalize hg : min (c.vq * tokens / (c.vt + tokens) % M) c.raised = gross at h
  split at h
  · cases h
  rename_i fee' ef
  obtain ⟨hb, hf, hle⟩ := fee_inv ef
  split at h
  · cases h
  cases h
  have hq : gross ≤ c.vq * tokens / (c.vt + tokens) := by
    have := Nat.mod_le (c.vq * tokens / (c.vt + tokens)) M
    omega
  have hvt : 0 < c.vt := by unfold Curve.vt; omega
  have hvq : gross ≤ c.vq := by unfold Curve.vq; omega
  have prod := sell_product v (by omega) (by omega) (quotient_covers _ _ _ _ hq hvq)
  simp only [Curve.sellFill]
  refine ⟨⟨⟨⟨rfl, rfl, rfl, rfl⟩, ⟨v1, v2, ⟨v3, v4⟩, ?_, ?_⟩, ?_, Or.inl prod⟩, ?_, ?_, ?_, ?_⟩,
    trivial⟩
  · arith
  · arith
  · omega
  · arith
  · arith
  · arith
  · simp only
    have e : gross - fee' + (gross - (gross - fee')) = gross := by omega
    rw [e, ← hf]
    omega

/-- **Exact-out sells** pay exactly the quote asked for. -/
theorem sellExactOut_sound {c : Curve} (v : c.Valid) {quote bps : Nat} {f : Fill}
    (h : c.sellExactOut quote bps = some f) : Sell c bps f ∧ f.amountOut = quote := by
  have ⟨v1, v2, ⟨v3, v4⟩, v5, v6⟩ := v
  unfold Curve.sellExactOut at h
  split at h
  · cases h
  split at h
  · cases h
  rename_i gross eg
  obtain ⟨g1, g2⟩ := gross_fee eg
  split at h
  · cases h
  simp only at h
  have covers := ceilDiv_covers (c.vt * gross) (c.vq - gross) (by omega)
  generalize ceilDiv (c.vt * gross) (c.vq - gross) = tokens at *
  split at h
  · cases h
  cases h
  have prod := sell_product v (by omega) (by omega) covers
  simp only [Curve.sellFill]
  refine ⟨⟨⟨⟨rfl, rfl, rfl, rfl⟩, ⟨v1, v2, ⟨v3, v4⟩, ?_, ?_⟩, ?_, Or.inl prod⟩, ?_, ?_, ?_, ?_⟩,
    trivial⟩
  · arith
  · arith
  · omega
  · arith
  · arith
  · arith
  · simp only
    have e : quote + (gross - quote) = gross := by omega
    rw [e]
    exact g2

/-! ## Any sequence of trades -/

/-- What everyone together has paid the curve and been paid by it. -/
structure Ledger where
  quoteIn : Nat
  quoteOut : Nat
  fees : Nat
  tokensIn : Nat
  tokensOut : Nat

/-- Any number of trades, by anyone, in either direction and mode, at any fee rates. -/
inductive Trades (start : Curve) : Curve → Ledger → Prop
  | none : Trades start start ⟨0, 0, 0, 0, 0⟩
  | buy {c l bps f} (amount : Nat) : Trades start c l →
      (c.buyExactIn amount bps = some f ∨ c.buyExactOut amount bps = some f) →
      Trades start f.after ⟨l.quoteIn + f.amountIn, l.quoteOut, l.fees + f.fee,
        l.tokensIn, l.tokensOut + f.amountOut⟩
  | sell {c l bps f} (amount : Nat) : Trades start c l →
      (c.sellExactIn amount bps = some f ∨ c.sellExactOut amount bps = some f) →
      Trades start f.after ⟨l.quoteIn, l.quoteOut + f.amountOut, l.fees + f.fee,
        l.tokensIn + f.amountIn, l.tokensOut⟩

/-- What any sequence of trades keeps true. -/
structure Reached (start c : Curve) (l : Ledger) : Prop where
  shape : SameShape start c
  valid : c.Valid
  quote : start.raised + l.quoteIn = c.raised + l.quoteOut + l.fees
  tokens : start.sold + l.tokensOut = c.sold + l.tokensIn
  product : start.vq * start.vt ≤ c.vq * c.vt ∨
    (c.raised = c.threshold ∧ start.raised < c.threshold)
  started : c = start ∨ start.raised < start.threshold

theorem Reached.next {start c d : Curve} {l m : Ledger} (r : Reached start c l) (s : Step c d)
    (hq : start.raised + m.quoteIn = d.raised + m.quoteOut + m.fees)
    (ht : start.sold + m.tokensOut = d.sold + m.tokensIn) : Reached start d m := by
  obtain ⟨a1, a2, a3, a4⟩ := r.shape
  obtain ⟨b1, b2, b3, b4⟩ := s.shape
  have opened : start.raised < start.threshold := by
    rcases r.started with e | h
    · rw [← e]; exact s.wasOpen
    · exact h
  refine ⟨⟨by omega, by omega, by omega, by omega⟩, s.valid, hq, ht, ?_, Or.inr opened⟩
  rcases s.product with p | p
  · rcases r.product with q | ⟨q, _⟩
    · exact Or.inl (Nat.le_trans q p)
    · have := s.wasOpen
      omega
  · exact Or.inr ⟨p, by omega⟩

theorem trades_reached {start c : Curve} {l : Ledger} (v : start.Valid)
    (h : Trades start c l) : Reached start c l := by
  induction h with
  | none => exact ⟨⟨rfl, rfl, rfl, rfl⟩, v, rfl, rfl, Or.inl (Nat.le_refl _), Or.inl rfl⟩
  | buy amount _ hf ih =>
    rename_i c l bps f _
    have b : Buy c bps f := by
      rcases hf with h | h
      · exact (buyExactIn_sound ih.valid h).1
      · exact (buyExactOut_sound ih.valid h).1
    have := ih.quote; have := ih.tokens; have := b.sold; have := b.raised
    exact ih.next b.step (by arith) (by arith)
  | sell amount _ hf ih =>
    rename_i c l bps f _
    have s : Sell c bps f := by
      rcases hf with h | h
      · exact (sellExactIn_sound ih.valid h).1
      · exact (sellExactOut_sound ih.valid h).1
    have := ih.quote; have := ih.tokens; have := s.sold; have := s.raised
    exact ih.next s.step (by arith) (by arith)

/-- **The curve can always pay.** From launch, whatever anyone trades, the quote it has been
paid is exactly what it still counts as raised plus everything it has paid out and every fee,
the tokens out are exactly what it counts as sold, and it never sells or raises past its
limits. -/
theorem always_solvent {start c : Curve} {l : Ledger} (v : start.Valid)
    (h0 : start.raised = 0) (h1 : start.sold = 0) (h : Trades start c l) :
    l.quoteIn = c.raised + l.quoteOut + l.fees ∧ l.tokensOut = c.sold + l.tokensIn ∧
      c.raised ≤ start.threshold ∧ c.sold ≤ start.curveTokens := by
  have r := trades_reached v h
  obtain ⟨_, _, s3, s4⟩ := r.shape
  have := r.quote; have := r.tokens; have := r.valid.raised; have := r.valid.sold
  omega

/-- **Nobody can trade quote or tokens out for free.** No sequence of trades, by any number of
people and at any fee rates, leaves the curve with less quote raised unless it got tokens
back, nor with fewer tokens unless it raised more. -/
theorem no_free_trades {start c : Curve} {l : Ledger} (v : start.Valid)
    (h : Trades start c l) :
    (c.raised < start.raised → c.sold < start.sold) ∧
      (start.sold < c.sold → start.raised < c.raised) := by
  have r := trades_reached v h
  obtain ⟨s1, s2, s3, s4⟩ := r.shape
  have w := r.valid
  have h1 := w.sold; have h2 := w.tokens; have h3 := w.raised; have h4 := w.quote
  have h5 := v.sold; have h6 := v.tokens; have h7 := v.raised; have h8 := v.quote
  rcases r.product with p | ⟨p, q⟩
  · constructor
    · intro hr
      apply Nat.lt_of_not_le
      intro hs
      have a : c.vq < start.vq := by unfold Curve.vq; omega
      have b : c.vt ≤ start.vt := by unfold Curve.vt; omega
      have pos : 0 < start.vt := by unfold Curve.vt; omega
      have := Nat.mul_lt_mul_of_lt_of_le a b pos
      omega
    · intro hs
      apply Nat.lt_of_not_le
      intro hr
      have a : c.vq ≤ start.vq := by unfold Curve.vq; omega
      have b : c.vt < start.vt := by unfold Curve.vt; omega
      have pos : 0 < start.vq := by unfold Curve.vq; omega
      have := Nat.mul_lt_mul_of_le_of_lt a b pos
      omega
  · exact ⟨fun _ => by omega, fun _ => by omega⟩

/-- **Round trips never profit.** If everyone together ends with the tokens they started
with, they have been paid no more than they paid, less the fees. -/
theorem round_trips_lose {start c : Curve} {l : Ledger} (v : start.Valid)
    (h : Trades start c l) (even : l.tokensIn = l.tokensOut) :
    l.quoteOut + l.fees ≤ l.quoteIn := by
  have r := trades_reached v h
  have := r.quote; have := r.tokens
  have := (no_free_trades v h).1
  omega

/-! ## The split chosen at launch -/

/-- `Shape`. -/
structure Shape where
  virtualQuote : Nat
  virtualTokens : Nat
  curveTokens : Nat
  graduationTokens : Nat
  allocation : Nat
  leftover : Nat

/-- `solve_split`, with every refusal as `none`. -/
def solveSplit (supply soldBps poolBps threshold : Nat) : Option Shape :=
  let shares := soldBps + poolBps
  if shares > BPS then none
  else
    let s := supply * soldBps / BPS % M
    let p := supply * poolBps / BPS % M
    let allocation := supply * (BPS - shares) / BPS % M
    let leftover := supply - s - p - allocation
    if s ≤ p then none
    else if p = 0 ∨ threshold = 0 then none
    else
      let v := ceilDiv (p * threshold) (s - p)
      if v ≥ M then none
      else if p * (v + threshold) ≥ W then none
      else
        let aboveSold := p * (v + threshold) / threshold
        if s + aboveSold ≥ M then none
        else some ⟨v, s + aboveSold, s, p, allocation, leftover⟩

/-- The curve a launch starts with. -/
def Shape.start (x : Shape) (threshold : Nat) : Curve :=
  ⟨x.virtualQuote, x.virtualTokens, x.curveTokens, threshold, 0, 0⟩

/-- **A launch's numbers add up:** its parts are exactly the supply, with at most 2 units of
dust, and the curve it starts is a valid one, so everything above holds for it. -/
theorem solveSplit_sound {supply soldBps poolBps threshold : Nat} {x : Shape}
    (hs : supply < M) (ht : threshold < M)
    (h : solveSplit supply soldBps poolBps threshold = some x) :
    x.curveTokens + x.graduationTokens + x.allocation + x.leftover = supply ∧
      x.leftover ≤ 2 ∧ 0 < x.graduationTokens ∧ x.graduationTokens < x.curveTokens ∧
      0 < threshold ∧
      x.graduationTokens * threshold ≤
        x.virtualQuote * (x.curveTokens - x.graduationTokens) ∧
      x.virtualTokens - x.curveTokens =
        x.graduationTokens * (x.virtualQuote + threshold) / threshold ∧
      (x.start threshold).Valid := by
  unfold solveSplit at h
  simp only at h
  split at h
  · cases h
  rename_i hshares
  have share : ∀ b, b ≤ BPS → supply * b / BPS % M = supply * b / BPS := by
    intro b hb
    apply Nat.mod_eq_of_lt
    apply Nat.lt_of_le_of_lt _ hs
    apply Nat.div_le_of_le_mul
    rw [Nat.mul_comm]
    exact Nat.mul_le_mul_right _ hb
  rw [share soldBps (by omega), share poolBps (by omega), share (BPS - (soldBps + poolBps))
    (by omega)] at h
  have total : supply * soldBps + supply * poolBps + supply * (BPS - (soldBps + poolBps))
      = supply * BPS := by
    rw [← Nat.mul_add, ← Nat.mul_add]
    congr 1
    omega
  generalize supply * soldBps = a at *
  generalize supply * poolBps = b at *
  generalize supply * (BPS - (soldBps + poolBps)) = d at *
  split at h
  · cases h
  split at h
  · cases h
  have hgap : 0 < a / BPS - b / BPS := by omega
  have covers := ceilDiv_covers (b / BPS * threshold) (a / BPS - b / BPS) hgap
  generalize ceilDiv (b / BPS * threshold) (a / BPS - b / BPS) = v at *
  split at h
  · cases h
  split at h
  · cases h
  split at h
  · cases h
  cases h
  have hv : 0 < v := by
    apply Nat.pos_of_ne_zero
    intro e
    rw [e, Nat.zero_mul] at covers
    have : 0 < b / BPS * threshold := Nat.mul_pos (by omega) (by omega)
    omega
  have above : 0 < b / BPS * (v + threshold) / threshold := by
    apply Nat.div_pos _ (by omega)
    exact Nat.le_trans (Nat.le_add_left _ v) (Nat.le_mul_of_pos_left _ (by omega))
  simp only [Shape.start]
  refine ⟨by omega, by omega, by omega, by omega, by omega, covers, by omega, ?_⟩
  exact ⟨hv, by arith, ⟨by arith, ht⟩, Nat.zero_le _, Nat.zero_le _⟩

/-! ## Graduation -/

/-- `graduation_amounts`. -/
def Curve.graduationAmounts (c : Curve) (quote tokens : Nat) : Option (Nat × Nat) :=
  let poolTokens := min (quote * c.vt / c.vq) tokens % M
  if quote > 0 ∧ poolTokens > 0 then some (quote, poolTokens) else none

/-- **The pool never opens below the curve's final price,** and never takes more tokens than
are set aside for it. -/
theorem graduation_price {c : Curve} {quote tokens q t : Nat}
    (h : c.graduationAmounts quote tokens = some (q, t)) :
    q = quote ∧ 0 < t ∧ t ≤ tokens ∧ c.vq * t ≤ q * c.vt := by
  unfold Curve.graduationAmounts at h
  simp only at h
  split at h
  · cases h
    have h1 := Nat.mod_le (min (quote * c.vt / c.vq) tokens) M
    refine ⟨rfl, by omega, by omega, ?_⟩
    have h2 : min (quote * c.vt / c.vq) tokens % M ≤ quote * c.vt / c.vq := by omega
    rw [Nat.mul_comm c.vq]
    exact Nat.le_trans (Nat.mul_le_mul_right _ h2) (Nat.div_mul_le_self _ _)
  · cases h

/-- **A full curve hands over what it promised.** Once every token is sold and the threshold
raised, that quote is worth the pool's share at the final price, to within one unit, so the
share always covers it. -/
theorem graduation_covered {supply soldBps poolBps threshold : Nat} {x : Shape} {c : Curve}
    (hs : supply < M) (ht : threshold < M)
    (h : solveSplit supply soldBps poolBps threshold = some x)
    (shape : SameShape (x.start threshold) c)
    (full : c.sold = x.curveTokens ∧ c.raised = threshold) :
    threshold * c.vt / c.vq ≤ x.graduationTokens ∧
      x.graduationTokens ≤ threshold * c.vt / c.vq + 1 := by
  obtain ⟨_, _, _, _, tpos, _, above, _⟩ := solveSplit_sound hs ht h
  obtain ⟨s1, s2, _, _⟩ := shape
  have e1 : c.vt = x.graduationTokens * (x.virtualQuote + threshold) / threshold := by
    unfold Curve.vt
    simp only [Shape.start] at s2
    rw [s2, full.1, above]
  have e2 : c.vq = x.virtualQuote + threshold := by
    unfold Curve.vq
    simp only [Shape.start] at s1
    rw [s1, full.2]
  rw [e1, e2]
  generalize x.graduationTokens = p
  have hsum : threshold ≤ x.virtualQuote + threshold := Nat.le_add_left _ _
  generalize x.virtualQuote + threshold = sum at *
  have h1 := Nat.div_add_mod (p * sum) threshold
  have h2 := Nat.mod_lt (p * sum) tpos
  generalize p * sum / threshold = q at *
  constructor
  · apply Nat.div_le_of_le_mul
    rw [Nat.mul_comm sum]
    omega
  · have : p ≤ (threshold * q + sum) / sum := by
      rw [Nat.le_div_iff_mul_le (by omega)]
      omega
    rwa [Nat.add_div_right _ (by omega)] at this

/-! ## Refunds -/

/-- `refund_payout`. -/
def refundPayout (tokens pool sold : Nat) : Option Nat :=
  if sold = 0 ∨ tokens > sold then none else some (tokens * pool / sold % M)

/-- Each redemption paid at the rate fixed when the refund began. -/
def refundAll (pool sold : Nat) : List Nat → Option Nat
  | [] => some 0
  | t :: rest =>
    match refundPayout t pool sold, refundAll pool sold rest with
    | some a, some b => some (a + b)
    | _, _ => none

/-- **Refunds never run out.** However the sold tokens are redeemed, in any number of pieces
and any order, the payouts add up to at most the refund pool, and redeeming everything at
once pays all of it. -/
theorem refunds_covered (pool sold : Nat) (hp : pool < M) (hs : 0 < sold) :
    (∀ l paid, l.sum ≤ sold → refundAll pool sold l = some paid → paid ≤ pool) ∧
      refundPayout sold pool sold = some pool := by
  constructor
  · have key : ∀ l paid, refundAll pool sold l = some paid → paid * sold ≤ l.sum * pool := by
      intro l
      induction l with
      | nil => intro paid h; cases h; simp
      | cons t rest ih =>
        intro paid h
        unfold refundAll at h
        split at h
        · rename_i a b ea eb
          cases h
          have h1 := ih b eb
          have h2 : a * sold ≤ t * pool := by
            unfold refundPayout at ea
            split at ea
            · cases ea
            · cases ea
              exact Nat.le_trans (Nat.mul_le_mul_right _ (Nat.mod_le _ _))
                (Nat.div_mul_le_self _ _)
          rw [List.sum_cons, Nat.add_mul, Nat.add_mul]
          omega
        · cases h
    intro l paid hl h
    apply Nat.le_of_mul_le_mul_right _ hs
    refine Nat.le_trans (key l paid h) ?_
    rw [Nat.mul_comm pool]
    exact Nat.mul_le_mul_right _ hl
  · unfold refundPayout
    rw [ite_eq_right (by omega), Nat.mul_div_cancel_left _ hs, Nat.mod_eq_of_lt hp]

/-! ## The price check after seeding -/

/-- One factor of `Wide::product`: multiplies little-endian limbs, returning the carry. -/
def mulLimbs (factor : Nat) : List Nat → Nat → List Nat × Nat
  | [], carry => ([], carry)
  | limb :: rest, carry =>
    let value := limb * factor + carry
    let (out, last) := mulLimbs factor rest (value / M)
    (value % M :: out, last)

/-- `Wide::product`, dropping each carry out of the fifth limb as the Rust does. -/
def wideProduct (factors : List Nat) : List Nat :=
  factors.foldl (fun limbs factor => (mulLimbs factor limbs 0).1) [1, 0, 0, 0, 0]

/-- `Wide`'s order: the most significant limb that differs decides. -/
def wideLe : List Nat → List Nat → Bool
  | a :: as, b :: bs => if as = bs then a ≤ b else wideLe as bs
  | _, _ => true

/-- The number the limbs stand for. -/
def limbsValue : List Nat → Nat
  | [] => 0
  | limb :: rest => limb + M * limbsValue rest

theorem mulLimbs_exact (factor : Nat) (hf : factor < M) :
    ∀ limbs carry, (∀ x ∈ limbs, x < M) → carry < M →
      limbsValue (mulLimbs factor limbs carry).1 +
          M ^ limbs.length * (mulLimbs factor limbs carry).2
        = limbsValue limbs * factor + carry ∧
      (∀ x ∈ (mulLimbs factor limbs carry).1, x < M) ∧
      (mulLimbs factor limbs carry).1.length = limbs.length := by
  intro limbs
  induction limbs with
  | nil => intro carry _ _; simp [mulLimbs, limbsValue]
  | cons limb rest ih =>
    intro carry hl hc
    have hlimb : limb < M := hl limb (List.mem_cons_self ..)
    have fits : (limb * factor + carry) / M < M := by
      rw [Nat.div_lt_iff_lt_mul (by decide)]
      have h1 : limb * factor ≤ (M - 1) * (M - 1) :=
        Nat.mul_le_mul (by omega) (by omega)
      have h2 : (M - 1) * (M - 1) + M ≤ M * M := by decide
      omega
    obtain ⟨e, hout, hlen⟩ := ih ((limb * factor + carry) / M)
      (fun x hx => hl x (List.mem_cons_of_mem _ hx)) fits
    simp only [mulLimbs, limbsValue, List.length_cons]
    refine ⟨?_, ?_, by rw [hlen]⟩
    · have hd := Nat.div_add_mod (limb * factor + carry) M
      rw [Nat.pow_succ, Nat.mul_comm (M ^ rest.length) M, Nat.mul_assoc, Nat.add_mul,
        Nat.mul_assoc M]
      have := congrArg (M * ·) e
      simp only [Nat.mul_add] at this
      omega
    · intro x hx
      rcases List.mem_cons.mp hx with rfl | hx
      · exact Nat.mod_lt _ (by decide)
      · exact hout x hx

/-- **The wide product is exact** whenever it fits in the five limbs. -/
theorem wideProduct_exact (factors : List Nat) (hf : ∀ x ∈ factors, 0 < x ∧ x < M)
    (fits : factors.foldl (· * ·) 1 < M ^ 5) :
    limbsValue (wideProduct factors) = factors.foldl (· * ·) 1 ∧
      (∀ x ∈ wideProduct factors, x < M) ∧ (wideProduct factors).length = 5 := by
  have grows : ∀ (l : List Nat) (a : Nat), (∀ x ∈ l, 0 < x) → a ≤ l.foldl (· * ·) a := by
    intro l
    induction l with
    | nil => intro a _; exact Nat.le_refl _
    | cons x xs ih =>
      intro a h
      exact Nat.le_trans (Nat.le_mul_of_pos_right _ (h x (List.mem_cons_self ..)))
        (ih (a * x) fun y hy => h y (List.mem_cons_of_mem _ hy))
  have key : ∀ (l : List Nat) (limbs : List Nat), (∀ x ∈ l, 0 < x ∧ x < M) →
      (∀ x ∈ limbs, x < M) → limbs.length = 5 →
      l.foldl (· * ·) (limbsValue limbs) < M ^ 5 →
      limbsValue (l.foldl (fun ls f => (mulLimbs f ls 0).1) limbs)
          = l.foldl (· * ·) (limbsValue limbs) ∧
        (∀ x ∈ l.foldl (fun ls f => (mulLimbs f ls 0).1) limbs, x < M) ∧
        (l.foldl (fun ls f => (mulLimbs f ls 0).1) limbs).length = 5 := by
    intro l
    induction l with
    | nil => intro limbs _ h1 h2 _; exact ⟨rfl, h1, h2⟩
    | cons x xs ih =>
      intro limbs hx h1 h2 h3
      obtain ⟨e, h4, h5⟩ := mulLimbs_exact x (hx x (List.mem_cons_self ..)).2 limbs 0 h1
        (by decide)
      have hxs := fun y hy => hx y (List.mem_cons_of_mem _ hy)
      simp only [List.foldl_cons] at h3 ⊢
      have small := Nat.lt_of_le_of_lt (grows xs _ fun y hy => (hxs y hy).1) h3
      rw [h2, Nat.add_zero] at e
      have nocarry : (mulLimbs x limbs 0).2 = 0 := by
        apply Nat.eq_zero_of_not_pos
        intro pos
        have := Nat.le_mul_of_pos_right (M ^ 5) pos
        omega
      rw [nocarry, Nat.mul_zero, Nat.add_zero] at e
      rw [← e] at h3 ⊢
      exact ih _ hxs h4 (h5.trans h2) h3
  exact key factors [1, 0, 0, 0, 0] hf (by decide) rfl fits

/-- Comparing limbs compares the numbers. -/
theorem wideLe_iff : ∀ a b : List Nat, a.length = b.length → (∀ x ∈ a, x < M) →
    (∀ x ∈ b, x < M) →
    (wideLe a b = true ↔ limbsValue a ≤ limbsValue b) ∧
      (limbsValue a = limbsValue b → a = b) := by
  intro a
  induction a with
  | nil =>
    intro b hl _ _
    cases b with
    | nil => simp [wideLe]
    | cons _ _ => cases hl
  | cons x xs ih =>
    intro b hl ha hb
    cases b with
    | nil => cases hl
    | cons y ys =>
      have hx := ha x (List.mem_cons_self ..)
      have hy := hb y (List.mem_cons_self ..)
      obtain ⟨h1, h2⟩ := ih ys (Nat.succ.inj hl)
        (fun z hz => ha z (List.mem_cons_of_mem _ hz))
        (fun z hz => hb z (List.mem_cons_of_mem _ hz))
      simp only [wideLe, limbsValue]
      constructor
      · split
        · rename_i e
          subst e
          simp
        · rename_i ne
          rw [h1]
          have : limbsValue xs ≠ limbsValue ys := fun e => ne (h2 e)
          generalize limbsValue xs = p at *
          generalize limbsValue ys = q at *
          simp only [M] at *
          omega
      · intro e
        have h3 : limbsValue xs = limbsValue ys := by
          generalize limbsValue xs = p at *
          generalize limbsValue ys = q at *
          simp only [M] at *
          omega
        rw [h3] at e
        rw [h2 h3, Nat.add_right_cancel e]

/-- `mid_price_within`. -/
def midPriceWithin (offeredQuote offeredTokens buyIn buyOut sellIn sellOut tolerance : Nat) :
    Bool :=
  if tolerance ≥ BPS then true
  else if [offeredQuote, offeredTokens, buyIn, buyOut, sellIn, sellOut].contains 0 then false
  else
    let pool := wideProduct [BPS * BPS, buyIn, sellOut, offeredTokens, offeredTokens]
    let bound := fun bps =>
      wideProduct [bps * bps, offeredQuote, offeredQuote, buyOut, sellIn]
    wideLe (bound (BPS - tolerance)) pool && wideLe pool (bound (BPS + tolerance))

/-- **The price check is exact.** Below a 100% tolerance it accepts a pool exactly when both
probes traded and `(1 − t)² ≤ (buy price × sell price) / offered² ≤ (1 + t)²`, written
without division. Nothing overflows or rounds. -/
theorem midPriceWithin_exact (Q K bi bo si so t : Nat) (hQ : Q < M) (hK : K < M)
    (h1 : bi < M) (h2 : bo < M) (h3 : si < M) (h4 : so < M) (ht : t < BPS) :
    midPriceWithin Q K bi bo si so t = true ↔
      (0 < Q ∧ 0 < K ∧ 0 < bi ∧ 0 < bo ∧ 0 < si ∧ 0 < so) ∧
        (BPS - t) * (BPS - t) * Q * Q * bo * si ≤ BPS * BPS * bi * so * K * K ∧
        BPS * BPS * bi * so * K * K ≤ (BPS + t) * (BPS + t) * Q * Q * bo * si := by
  have product : ∀ a b c d e, 0 < a → a < 2 ^ 32 → 0 < b → b < M → 0 < c → c < M → 0 < d →
      d < M → 0 < e → e < M →
      limbsValue (wideProduct [a, b, c, d, e]) = a * b * c * d * e ∧
        (∀ x ∈ wideProduct [a, b, c, d, e], x < M) ∧
        (wideProduct [a, b, c, d, e]).length = 5 := by
    intro a b c d e a0 a1 b0 b1 c0 c1 d0 d1 e0 e1
    have := wideProduct_exact [a, b, c, d, e] (by
      intro x hx
      simp only [List.mem_cons, List.not_mem_nil, or_false] at hx
      have : (2 : Nat) ^ 32 < M := by decide
      rcases hx with rfl | rfl | rfl | rfl | rfl <;> omega) (by
      simp only [List.foldl_cons, List.foldl_nil, Nat.one_mul]
      have s1 := Nat.mul_lt_mul_of_lt_of_lt a1 b1
      have s2 := Nat.mul_lt_mul_of_lt_of_lt s1 c1
      have s3 := Nat.mul_lt_mul_of_lt_of_lt s2 d1
      have s4 := Nat.mul_lt_mul_of_lt_of_lt s3 e1
      exact Nat.lt_trans s4 (by decide))
    simpa only [List.foldl_cons, List.foldl_nil, Nat.one_mul] using this
  unfold midPriceWithin
  rw [ite_eq_right (by omega)]
  by_cases zero : [Q, K, bi, bo, si, so].contains 0 = true
  · rw [ite_eq_left zero]
    simp only [List.contains_cons, List.contains_nil, Bool.or_eq_true, beq_iff_eq] at zero
    constructor
    · intro h; cases h
    · intro ⟨_, _⟩; simp at zero; omega
  · rw [ite_eq_right zero]
    have pos : 0 < Q ∧ 0 < K ∧ 0 < bi ∧ 0 < bo ∧ 0 < si ∧ 0 < so := by
      simp at zero
      omega
    obtain ⟨p1, p2, p3, p4, p5, p6⟩ := pos
    have square : ∀ n, 0 < n → n < 2 * BPS → 0 < n * n ∧ n * n < 2 ^ 32 := fun n a b =>
      ⟨Nat.mul_pos a a, Nat.lt_trans (Nat.mul_lt_mul_of_lt_of_lt b b) (by decide)⟩
    obtain ⟨l0, l1⟩ := square (BPS - t) (by omega) (by omega)
    obtain ⟨u0, u1⟩ := square (BPS + t) (by omega) (by omega)
    obtain ⟨a1, a2, a3⟩ := product _ _ _ _ _ l0 l1 p1 hQ p1 hQ p4 h2 p5 h3
    obtain ⟨b1, b2, b3⟩ := product _ _ _ _ _ u0 u1 p1 hQ p1 hQ p4 h2 p5 h3
    obtain ⟨c1, c2, c3⟩ := product (BPS * BPS) _ _ _ _ (by decide) (by decide) p3 h1 p6 h4
      p2 hK p2 hK
    simp only [Bool.and_eq_true]
    rw [(wideLe_iff _ _ (a3.trans c3.symm) a2 c2).1, (wideLe_iff _ _ (c3.trans b3.symm) c2 b2).1,
      a1, b1, c1]
    exact ⟨fun h => ⟨⟨p1, p2, p3, p4, p5, p6⟩, h⟩, fun h => h.2⟩

/-! ## The launch fee -/

/-- `launch_fee_bps`. `min … (M - 1)` is `saturating_add`. -/
def launchFeeBps (startBps startSlot decaySlots slot : Nat) : Nat :=
  let stop := min (startSlot + decaySlots) (M - 1)
  if decaySlots = 0 ∨ slot ≥ stop then 0
  else startBps * (stop - max slot startSlot) / decaySlots % 2 ^ 16

/-- The launch fee is never above its starting rate, never rises, and ends. -/
theorem launchFeeBps_falls (startBps startSlot decaySlots slot later : Nat)
    (hb : startBps < 2 ^ 16) (h : slot ≤ later) :
    launchFeeBps startBps startSlot decaySlots slot ≤ startBps ∧
      launchFeeBps startBps startSlot decaySlots later ≤
        launchFeeBps startBps startSlot decaySlots slot ∧
      (startSlot + decaySlots ≤ slot → launchFeeBps startBps startSlot decaySlots slot = 0) := by
  have bound : ∀ s, 0 < decaySlots →
      startBps * (min (startSlot + decaySlots) (M - 1) - max s startSlot) / decaySlots
        ≤ startBps := by
    intro s hd
    apply Nat.div_le_of_le_mul
    rw [Nat.mul_comm]
    exact Nat.mul_le_mul_right _ (by omega)
  unfold launchFeeBps
  simp only
  by_cases hd : decaySlots = 0
  · simp [hd]
  · have hd' : 0 < decaySlots := by omega
    rw [Nat.mod_eq_of_lt (Nat.lt_of_le_of_lt (bound slot hd') hb),
      Nat.mod_eq_of_lt (Nat.lt_of_le_of_lt (bound later hd') hb)]
    have b1 := bound slot hd'
    refine ⟨by split <;> omega, ?_, ?_⟩
    · by_cases h1 : later ≥ min (startSlot + decaySlots) (M - 1)
      · rw [ite_eq_left (Or.inr h1)]
        exact Nat.zero_le _
      · rw [ite_eq_right (by omega), ite_eq_right (by omega)]
        exact Nat.div_le_div_right (Nat.mul_le_mul_left _ (by omega))
    · intro h1
      rw [ite_eq_left (by omega)]

-- Only Lean's standard axioms, and no `sorry`.
#print axioms grossForNet_exact
#print axioms always_solvent
#print axioms no_free_trades
#print axioms round_trips_lose
#print axioms solveSplit_sound
#print axioms graduation_price
#print axioms graduation_covered
#print axioms refunds_covered
#print axioms midPriceWithin_exact
#print axioms launchFeeBps_falls

end BondingCurve
