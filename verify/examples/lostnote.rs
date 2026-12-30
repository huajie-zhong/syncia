use verify::{events::{Event::*,run}, sim::*};
fn main(){ let q=Sync([None;2]); let mut n=0; let mut odd=0; let mut shown=0;
 for a in 0..40 { for b in a+1..60 { for (f,d) in [(0,0),(1,0),(0,1),(1,1),(2,0),(2,2),(3,3)] { for l in 0..2 { let o=1-l;
  let e=vec![Save(l,1,Act::New),Save(l,0,Act::New),Sync([Some((a,Fault::Save{l,p:1,act:Act::Delete})),Some((b,Fault::Power{l:o,files:f,db:d,torn:false}))]),q];
  let mut w=World::new(""); for &x in &e { w.apply(x) } n+=1; if w.wrong.is_some(){println!("{e:?} {:?}",w.wrong);continue}
  let had=|k:usize| w.d[k].db().past().any(|x| number(&x.path)==1); 
  if had(l) && !had(o) && w.d[0].db().head.point==w.d[1].db().head.point && w.d[l].db().untold(None).is_empty() { odd+=1;
   for r in 0..8 { let mut e2=e.clone(); e2.push(Restore(l,r)); e2.push(q); let mut w=World::new(""); for &x in &e2 { w.apply(x) }
     let z=[w.d[0].live(1),w.d[1].live(1)]; if (z!=[0,0] && !w.cards()[1]) || w.wrong.is_some() || run("",&e2).is_some() { shown+=1; if shown<6 {println!("{e2:?} files {z:?} cards {:?} wrong {:?} end {:?}",w.cards(),w.wrong,run("",&e2))} } } } } } } }
 println!("{n} runs, {odd} where only one laptop knows, {shown} silently back") }
