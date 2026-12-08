// Expected values are what pact 5.4.1 prints for the quoted expression, with
// G1 = {'x:1,'y:2} and G2 the generator below.
use super::*;

const G2X: [&str; 2] = [
  "10857046999023057135944570762232829481370756359578518086990519993285655852781",
  "11559732032986387107991004021392285783925812861821192530917403151452391805634",
];
const G2Y: [&str; 2] = [
  "8495653923123431417604973247489272438418190587263600148770280649306958101930",
  "4082367875863433681332203403145435568316851327593401208105741076214120093531",
];
const P: &str = "21888242871839275222246405745257275088696311157297823662689037894645226208583";

fn int(s: &str) -> BigInt {
  s.parse().unwrap()
}

fn ints(s: &[&str]) -> Vec<BigInt> {
  s.iter().map(|s| int(s)).collect()
}

fn g1(x: &str, y: &str) -> G1Point {
  G1Point { x: int(x), y: int(y) }
}

fn g2(x: &[&str], y: &[&str]) -> G2Point {
  G2Point { x: ints(x), y: ints(y) }
}

fn gen1() -> G1Point {
  g1("1", "2")
}

fn gen2() -> G2Point {
  g2(&G2X, &G2Y)
}

fn inf2() -> G2Point {
  g2(&["0"], &["0"])
}

fn render1(p: &G1Point) -> String {
  format!("{} {}", p.x, p.y)
}

fn render2(p: &G2Point) -> String {
  let join = |c: &[BigInt]| c.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ");
  format!("[{}] [{}]", join(&p.x), join(&p.y))
}

const DOUBLE_G1: &str = "1368015179489954701390400359078579693043519447331113978918064868415326638035 \
                         9918110051302171585080402603319702774565515993150576347155970296011118125764";

const DOUBLE_G2: &str = "[18029695676650738226693292988307914797657423701064905010927197838374790804409 \
  14583779054894525174450323658765874724019480979794335525732096752006891875705] \
  [2140229616977736810657479771656733941598412651537078903776637920509952744750 \
  11474861747383700316476719153975578001603231366361248090558603872215261634898]";

#[test]
fn g1_addition() {
  // (point-add 'g1 G1 G1)
  assert_eq!(render1(&g1_add(&gen1(), &gen1()).unwrap()), DOUBLE_G1);
  // (point-add 'g1 G1 {'x:0,'y:0})
  assert_eq!(g1_add(&gen1(), &g1("0", "0")), Ok(gen1()));
  // (point-add 'g1 G1 {'x:1,'y:-2})
  assert_eq!(g1_add(&gen1(), &g1("1", "-2")), Ok(g1("0", "0")));
  // (point-add 'g1 {'x:P,'y:P} G1): coordinates reduce, so this is infinity.
  assert_eq!(g1_add(&g1(P, P), &gen1()), Ok(gen1()));
  // (point-add 'g1 G1 {'x:1,'y:3}) and (point-add 'g1 {'x:1,'y:P} G1)
  assert_eq!(g1_add(&gen1(), &g1("1", "3")), Err(CurveError::NotOnCurve));
  assert_eq!(g1_add(&g1("1", P), &gen1()), Err(CurveError::NotOnCurve));
}

#[test]
fn g1_scalar_multiplication() {
  let mul = |k: &str| render1(&g1_scalar_mul(&gen1(), &int(k)).unwrap());
  assert_eq!(mul("0"), "0 0");
  assert_eq!(mul("-1"), format!("1 {}", int(P) - BigInt::from(2)));
  assert_eq!(mul("2"), DOUBLE_G1);
  // The scalar reduces modulo the group order.
  assert_eq!(
    mul("21888242871839275222246405745257275088548364400416034343698204186575808495618"),
    "1 2"
  );
  assert_eq!(
    mul("123456789"),
    "9121282642809701931333593728297233225556711250127745709186816755779879923737 \
     8783642022119951289582979607207867126556038468480503109520224385365741455513"
  );
}

#[test]
fn g2_arithmetic() {
  let mul = |p: &G2Point, k: &str| g2_scalar_mul(p, &int(k)).map(|p| render2(&p));
  assert_eq!(mul(&gen2(), "2"), Ok(DOUBLE_G2.into()));
  assert_eq!(render2(&g2_add(&gen2(), &gen2()).unwrap()), DOUBLE_G2);
  assert_eq!(mul(&gen2(), "0"), Ok("[0] [0]".into()));
  assert_eq!(mul(&gen2(), "1"), Ok(render2(&gen2())));
  assert_eq!(g2_add(&gen2(), &inf2()), Ok(gen2()));
  assert_eq!(g2_add(&inf2(), &inf2()), Ok(inf2()));
  // (point-add 'g2 {'x:[],'y:[]} {'x:[0,0],'y:[0,0,0]})
  assert_eq!(g2_add(&g2(&[], &[]), &g2(&["0", "0"], &["0", "0", "0"])), Ok(inf2()));
  assert_eq!(
    mul(&gen2(), "987654321"),
    Ok(
      "[6290145982231384738074966365038828944845698038674138502655610483714605422009 \
       801151260611335460165145578655139439644723815179970173493264417463580420976] \
       [7104388331783540487822203877085417454795771769478266307570657875726917971553 \
       20010759952662045428129942237803352455477642709483925908689586853899117112468]"
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
    )
  );
  assert_eq!(
    mul(&gen2(), "-1"),
    Ok(format!(
      "[{} {}] [13392588948715843804641432497768002650278120570034223513918757245338268106653 \
       17805874995975841540914202342111839520379459829704422454583296818431106115052]",
      G2X[0], G2X[1]
    ))
  );
  let five = g2_scalar_mul(&gen2(), &int("5")).unwrap();
  let minus_five = g2_scalar_mul(&gen2(), &int("-5")).unwrap();
  assert_eq!(g2_add(&five, &minus_five), Ok(inf2()));
  // The group order times the generator is infinity.
  assert_eq!(
    mul(
      &gen2(),
      "21888242871839275222246405745257275088548364400416034343698204186575808495617"
    ),
    Ok("[0] [0]".into())
  );
}

#[test]
fn g2_keeps_unreduced_coordinates() {
  // x = [x0 + 1, x1, 1] is the generator's x, since u^2 = -1, but the
  // reference only reduces it when it multiplies.
  let x0_plus_1 = (int(G2X[0]) + BigInt::from(1)).to_string();
  let unreduced = g2(&[&x0_plus_1, G2X[1], "1"], &G2Y);
  let expected = format!("[{x0_plus_1} {} 1] [{} {}]", G2X[1], G2Y[0], G2Y[1]);
  // (point-add 'g2 {'x:[0],'y:[0]} XU) and (scalar-mult 'g2 XU 1)
  assert_eq!(render2(&g2_add(&inf2(), &unreduced).unwrap()), expected);
  assert_eq!(render2(&g2_scalar_mul(&unreduced, &int("1")).unwrap()), expected);
  // (scalar-mult 'g2 XU 2): doubling subtracts 2x, leaving -2 at u^2.
  assert_eq!(
    render2(&g2_scalar_mul(&unreduced, &int("2")).unwrap()),
    format!(
      "[18029695676650738226693292988307914797657423701064905010927197838374790804407 \
       14583779054894525174450323658765874724019480979794335525732096752006891875705 {}] \
       [2140229616977736810657479771656733941598412651537078903776637920509952744750 \
       11474861747383700316476719153975578001603231366361248090558603872215261634898]",
      int(P) - BigInt::from(2)
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
  );
  // (scalar-mult 'g2 XU 3)
  assert_eq!(
    render2(&g2_scalar_mul(&unreduced, &int("3")).unwrap()),
    "[2725019753478801796453339367788033689375851816420509565303521482350756874230 \
     7273165102799931111715871471550377909735733521218303035754523677688038059653 1] \
     [2512659008974376214222774206987427162027254181373325676825515531566330959255 \
     957874124722006818841961785324909313781880061366718538693995380805373202866]"
      .split_whitespace()
      .collect::<Vec<_>>()
      .join(" ")
  );
  // (point-add 'g2 XU G2): the x coordinates differ structurally but not in
  // value, so the slope divides by a multiple of u^2 + 1.
  assert_eq!(g2_add(&unreduced, &gen2()), Err(CurveError::DivisionByZero));
  // (pairing-check [G1] [XU]): the subgroup check hits the same division.
  assert_eq!(
    pairing_check(&[gen1()], &[unreduced], G2Check::Subgroup),
    Err(CurveError::DivisionByZero)
  );
  // Trailing zeros are dropped and coefficients reduce modulo p.
  let x0_minus_p = (int(G2X[0]) - int(P)).to_string();
  assert_eq!(g2_add(&g2(&[&x0_minus_p, G2X[1], "0", "0"], &G2Y), &inf2()), Ok(gen2()));
  // (point-add 'g2 {'x:[x0],'y:[1]} {'x:[0],'y:[0]})
  assert_eq!(g2_add(&g2(&[G2X[0]], &["1"]), &inf2()), Err(CurveError::NotOnCurve));
}

#[test]
fn pairings() {
  let mul1 = |k: &str| g1_scalar_mul(&gen1(), &int(k)).unwrap();
  let mul2 = |k: &str| g2_scalar_mul(&gen2(), &int(k)).unwrap();
  let check = |g1s: &[G1Point], g2s: &[G2Point]| pairing_check(g1s, g2s, G2Check::Subgroup);
  assert_eq!(check(&[], &[]), Ok(true));
  assert_eq!(check(&[gen1()], &[]), Ok(true));
  assert_eq!(check(&[gen1()], &[gen2()]), Ok(false));
  assert_eq!(check(&[gen1(), g1("1", "-2")], &[gen2(), gen2()]), Ok(true));
  assert_eq!(check(&[g1("0", "0")], &[gen2()]), Ok(true));
  assert_eq!(check(&[g1("1", "3")], &[gen2()]), Err(CurveError::NotOnCurve));
  assert_eq!(check(&[mul1("5"), mul1("-35")], &[mul2("7"), gen2()]), Ok(true));
  assert_eq!(check(&[mul1("5"), mul1("-36")], &[mul2("7"), gen2()]), Ok(false));
  // A third G1 point without a G2 partner is validated but not paired.
  assert_eq!(
    check(
      &[mul1("123456789"), mul1("-987654321"), gen1()],
      &[mul2("987654321"), mul2("123456789"), gen2()]
    ),
    Ok(false)
  );
  assert_eq!(
    check(
      &[mul1("123456789"), mul1("-987654321")],
      &[mul2("987654321"), mul2("123456789"), gen2()]
    ),
    Ok(true)
  );
  assert_eq!(check(&[gen1(), gen1()], &[gen2()]), Ok(false));
  assert_eq!(check(&[gen1(), g1("0", "0")], &[inf2(), gen2()]), Ok(true));
}

#[test]
fn pre_54_pairings_skip_the_subgroup_check() {
  // On the twist but outside the prime-order subgroup.
  let q = g2(
    &["2", "1"],
    &[
      "7292567877523311580221095596750716176434782432868683424513645834767876293070",
      "19659275751359636165940301690575149581329631496732780143538578556285923319774",
    ],
  );
  assert_eq!(
    pairing_check(&[gen1()], std::slice::from_ref(&q), G2Check::Subgroup),
    Err(CurveError::NotOnCurve)
  );
  // The rest run under (env-exec-config ["DisablePact54"]).
  let check = |g1s: &[G1Point], g2s: &[G2Point]| pairing_check(g1s, g2s, G2Check::OnCurve);
  let mul1 = |k: &str| g1_scalar_mul(&gen1(), &int(k)).unwrap();
  let q2 = g2_add(&q, &q).unwrap();
  let q3 = g2_scalar_mul(&q, &int("3")).unwrap();
  assert_eq!(check(&[gen1()], std::slice::from_ref(&q)), Ok(false));
  assert_eq!(check(&[gen1(), g1("1", "-2")], &[q.clone(), q.clone()]), Ok(true));
  assert_eq!(check(&[mul1("2"), g1("1", "-2")], &[q.clone(), q2]), Ok(false));
  assert_eq!(
    check(&[mul1("2"), g1("1", "-2")], &[q.clone(), g2_add(&q, &gen2()).unwrap()]),
    Ok(false)
  );
  assert_eq!(check(&[gen1(), mul1("-3")], &[q3.clone(), q]), Ok(false));
  assert_eq!(
    render2(&q3),
    "[20418159662246645669868304301417785972416340454514562434323400089960137050864 \
     4574359179074377814422470628606341387694496799584337708994371737519614094394] \
     [16420752648781820566696583528740791850590469538509282251483287928982194402810 \
     14766347875449794199879191710377506724946695893821190205691526720469267333639]"
  );
}
