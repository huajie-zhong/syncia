//! A deletion that only one laptop knows: after a cut the receiver refuses what it had confirmed.
use verify::{events::{Event::*,run}, sim::*};
fn main(){ let q=Sync([None;2]); let (mut n,mut odd,mut shown)=(0,0,0);
 for k in 15..60 { for (f,d) in [(0,0),(1,0),(0,1),(1,1),(2,0),(2,2),(3,3),(1,2),(0,2),(1,3),(5,1),(5,4)] { for l in 0..2 { for mid in [vec![],vec![Save(1-l,1,Act::Delete)],vec![Save(1-l,1,Act::New)],vec![Save(1-l,1,Act::New),q,Save(1-l,1,Act::Delete)]] { for x in 0..2 { let o=1-l;
  let mut e=vec![Save(l,1,Act::New),Sync([Some((k,Fault::Power{l:o,files:f,db:d,torn:false})),None])]; e.extend(mid.clone()); e.extend([q,Save(l,1,Act::Delete),q,Choose(1,x),q,q]);
  let mut w=World::new(""); for &x in &e { w.apply(x) } n+=1; if w.wrong.is_some(){println!("{e:?} {:?}",w.wrong);continue}
  let had=|k:usize| w.d[k].db().past().any(|x| number(&x.path)==1);
  for (a,b) in [(l,o),(o,l)] { if had(a) && !had(b) && w.d[0].db().head.point==w.d[1].db().head.point && !w.cards()[1] && w.d[0].live(1)==0 && w.d[1].live(1)==0 && w.d[a].db().untold(None).is_empty() { odd+=1;
   for r in 0..12 { let mut e2=e.clone(); e2.push(Restore(a,r)); e2.push(q); let mut w=World::new(""); for &x in &e2 { w.apply(x) }
     let z=[w.d[0].live(1),w.d[1].live(1)]; if z[0]!=0&&z[0]==z[1] && !w.cards()[1] { shown+=1; if shown<4 {println!("{e2:?} files {z:?} {:?} {:?}",w.wrong,run("",&e2))} } } } } } } } } }
 println!("{n} runs, {odd} where only one laptop knows, {shown} silently back") }
