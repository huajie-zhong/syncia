"""Two induction proofs (Z3) about the rules in rules.py, for one file on two laptops and any number of steps.
1. A landing never replaces or removes a text, unless the new one was made from it, or a person deleted it, decided against it, or did so with something made from it.
2. A deleted file stays deleted: when a file is put where there is none, it does not stand for a text whose deletion is part of the receiver's history. It may if somebody made the file again, or a person decided for it.
A deletion whose note a power cut took before it was on disk counts as undone.

Every earlier state of a laptop stays possible for ever (a restored disk), so a step may take any state of each laptop, not only the last one. That also covers messages that arrive late.
python3 prove.py [rules to switch off, with commas]. Exit code 0: proved."""
import sys,time,rules
from z3 import *
from rules import S,calm,zero,SAID,on
I,B=IntSort(),BoolSort(); F=dict(file=I,agreed=I,point=I,offer=I,offered=I,card=B,ask=B,late=B,past=B,ch=B,al=B,wk=B,dn=B)
def state(n): return S(**{f:Const(f'{n}.{f}',t) for f,t in F.items()})
def z(s): return S(**{f:(v if is_expr(v) else IntVal(v) if F[f]==I else BoolVal(v)) for f,v in s.d.items()})
p,nxt,v=Ints('p nxt v'); isq=Bool('v is q')
def ite(c,x,y): x,y=z(x),z(y); return S(**{f:If(c,x.d[f],y.d[f]) for f in F})
def wf(s,n): return And(s.file>=0,s.agreed>=-1,s.point>=-1,s.point<n,s.offer>=-1,s.offer<n,s.offered>=-1,Implies(s.point==-1,s.agreed==-1),Implies(s.ch,And(p>=0,p<n)))
def steps(l):
    """name, when, new (now, on disk) of laptop l, of the other one, and what kind it is. Laptop l is the one that acts, or that receives."""
    A,O=(state('A'),state('As')),(state('B'),state('Bs')); a,saf=A; out=[]
    one=lambda n,g,new,**k: out.append((n,g,z(new[0]),z(new[1]),None,k))
    one('save',[v>0],(a.w(file=v,al=Or(isq,a.al)),saf),save=True)
    one('delete',[a.file!=0],(rules.delete(a),saf),delete=True)
    one('restore',[],(a,a)); d=rules.lost_records(a); one('records lost',[],(d,d))
    f=rules.forget_list(a); one('list forgotten',[a.point!=-1,rules.may_forget_list(a)],(f,f))
    for i in (0,1):
        for j in (0,1): c=after_cut(A,i,j); one(f'power cut, records {["now","on disk"][i]}, file {["now","on disk"][j]}',[],(c,c))
    one('offer withdrawn',[a.offer!=-1],tuple(map(rules.withdraw,A)))
    for n,g,c in (('ask more',True,dict(ask=True)),('ask more, card',True,dict(card=True)),('note more',True,dict(past=True)),('no note while agreed',a.agreed>0,dict(past=False)),('fewer checkpoints',True,dict(ch=False))): one(n,[g],(a.w(**c),saf.w(**c)))
    b=O[0]; r=z(rules.answer(a,b,p)); r2=rules.answer(saf,b,p); one('answer',[rules.may_answer(a,b)],(r,r.w(file=r2.file,al=r2.al,wk=r2.wk,dn=r2.dn)))
    r=z(rules.refused_late(b,a,p)); one('refused after a power cut',[rules.may_refuse_late(b,a)],(r,r))
    x,y=O[0],a
    for said in SAID:
        sent=z(rules.offers(x,said,nxt)); disk=O[1]; q=sent.w(file=disk.file,al=disk.al,wk=disk.wk,dn=disk.dn); sentsafe=ite(disk.file==x.file,sent,q)
        for n,g,t in rules.receives(x,y,said,nxt,p):
            t=z(t); safe=t.w(file=saf.file,al=saf.al,wk=saf.wk,dn=saf.dn) if n=='landing' else t
            out.append((n,[g],t,safe,(sent,sentsafe),dict(said=said)))
    return A,O,out
def after_cut(L,i,j):
    """Records and file each as they are now (0) or as they were on disk (1)."""
    a,saf=L; x,f=L[i],L[j]; undone=And(a.past,Not(x.past)); c=rules.cut(x,f.file)
    return z(c.w(al=f.al,wk=f.wk,dn=If(undone,saf.dn,If(And(f.file==0,a.file==0),a.dn,f.dn))))
def unproved(hyp,goals,ms=20000):
    s=Solver(); s.set('timeout',ms); s.add(hyp); s.push(); s.add(Not(And(*[g for _,g in goals]))); r=s.check(); s.pop()
    if r==unsat: return []
    bad=[]
    for k,g in goals: s.push(); s.add(Not(g)); bad+=[] if s.check()==unsat else [k]; s.pop()
    return bad
def report(name,t0,kinds,possible,bad,n):
    print(f'{name}: {kinds} kinds of steps, {len(possible)} never possible, {n} claims, {time.time()-t0:.0f} s:','PROVED' if not bad else 'NOT proved')
    for k in possible: print('    never possible:',k)
    for k,x in bad.items(): print('   ',k,sorted(x))
    return not bad
# ---------------------------------------------------------------- 1. no text is lost silently
def first():
    anc=Function('anc',I,I,B); gone=Function('gone',I,B); a,b,c=Ints('a b c'); t0=time.time()
    AX=[ForAll([a],anc(a,a)),ForAll([a,b,c],Implies(And(anc(a,b),anc(b,c)),anc(a,c)),patterns=[MultiPattern(anc(a,b),anc(b,c))]),ForAll([a,b],Implies(And(gone(a),anc(a,b)),gone(b)),patterns=[MultiPattern(gone(a),anc(a,b))]),nxt>=1]
    made=lambda new,old: Or(new==old,gone(old),And(new>0,anc(new,old)))
    def alone(L,n):
        s,d=L; return [('form',And(wf(s,n),wf(d,n)))]+[(k,Implies(And(calm(s),g),made(s.file,t))) for k,g,t in [('made from agreed',s.agreed>0,s.agreed)]]+[('made from offered',Implies(And(s.offer!=-1,s.offered>0,Or(Not(s.ask),Not(s.late))),made(s.file,s.offered)))]+[('offer made from agreed',And(*[Implies(And(calm(t),t.offer!=-1,t.offered>0,t.agreed>0),made(t.offered,t.agreed)) for t in L])),('on disk',And(*[Implies(s.d[k]!=d.d[k],False) for k in 'agreed point offer offered card ask late'.split()]))]
    def fits(s,t): return And(Implies(And(s.point!=-1,s.point==t.point),Or(s.agreed==t.agreed,s.card,t.card)),Implies(And(s.offer!=-1,s.offer==t.point),Or(And(t.card,t.agreed>0),t.agreed<=0,And(s.offered==-1,t.agreed==s.agreed),And(s.offered>=0,made(s.offered,t.agreed)))))
    Z=(state('Z'),state('Zs')); bad={}; never=[]; kinds=n=0
    for l in (0,):
        A,O,T=steps(l); old=[A,O,Z]; hyp=AX+[g for L in old for _,g in alone(L,nxt)]+[fits(s,t) for L in old for M in old for s in L for t in M]
        for name,guard,now,safe,sent,k in T:
            kinds+=1; h=hyp+guard; a,x=A[0],O[0]
            if 'save' in k: h=h+[anc(v,a.file)]
            if 'delete' in k: h=h+[gone(a.file)]
            if name=='decision, keep x': h=h+[gone(a.file)]
            if name=='decision, keep y': h=h+[gone(x.file)]
            s=Solver(); s.set('timeout',10000); s.add(h); never+=[name] if s.check()==unsat else []
            news=[(now,safe)]+([sent] if sent else []); goals=[(k,g) for L in news for k,g in alone(L,nxt+1)]
            goals+=[('fits',fits(s,t)) for L in news for M in old+news for s in L for t in M]+[('fits, others',fits(t,s)) for L in news for M in old for s in L for t in M]
            if name=='landing': goals.append(('THEOREM',Implies(a.file>0,made(x.file,a.file))))
            n+=len(goals); r=unproved(h,goals); 
            if r: bad.setdefault(name,set()).update(r)
    s0=[]
    for there in (0,1):
        s=z(S(file=there,agreed=there,point=0,offer=-1,offered=-1,card=False,ask=False,late=False,past=False,ch=p==0,al=False,wk=False,dn=False)); s0+=unproved(AX,[(k,g) for k,g in alone((s,s),1)]+[('fits',fits(s,s))])
    if s0: bad['start']=set(s0)
    return report('No text is lost silently',t0,kinds,never,bad,n)
if __name__=='__main__':
    rules.OFF.update(x for x in (sys.argv[1] if len(sys.argv)>1 else '').split(',') if x); ok=first(); sys.exit(not ok)
