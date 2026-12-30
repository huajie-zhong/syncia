"""Induction proof (Z3) for the rules of verify/tla/Syncia.tla: any number of saves, syncs, decisions, restores, lost databases,
shortened lists, lost answers, power cuts and files in use. One file, two laptops.
Theorem: a landing never replaces or removes a text c, unless the new text was made from c, or a person deleted c or something made from it.
A deleted file that comes back: deleted.py. A change of the rules must be made here by hand as well."""
import sys,time
from z3 import *
F=dict(file=IntSort(),agreed=IntSort(),point=IntSort(),count=IntSort(),offer=IntSort(),offered=IntSort(),card=BoolSort(),ask=BoolSort())
anc=Function('anc',IntSort(),IntSort(),BoolSort()); gone=Function('gone',IntSort(),BoolSort()); nxt=Int('nxt')
a,b,c=Ints('a b c')
AX=[ForAll([a],anc(a,a)),ForAll([a,b,c],Implies(And(anc(a,b),anc(b,c)),anc(a,c)),patterns=[MultiPattern(anc(a,b),anc(b,c))]),
    ForAll([a,b],Implies(And(gone(a),anc(a,b)),gone(b)),patterns=[MultiPattern(gone(a),anc(a,b))]),nxt>=1]
class S:
    def __init__(s,n=None,**k): s.d=k if n is None else {f:Const(f'{n}.{f}',t) for f,t in F.items()}
    def __getattr__(s,k): return s.d[k]
    def w(s,**k): return S(**{**s.d,**k})
def ite(c,x,y): return S(**{f:If(c,x.d[f],y.d[f]) for f in F})
made=lambda new,old: Or(new==old,gone(old),And(new>0,anc(new,old)))
# ---- the invariant
def wf(s): return And(s.file>=0,s.agreed>=-1,s.point>=-1,s.point<nxt,s.offer>=-1,s.offer<nxt,s.offered>=-1,(s.point==-1)==(s.agreed==-1),Implies(s.offer!=-1,s.offered>=0))
calm=lambda s: And(Not(s.ask),Not(s.card))
D1=lambda s: Implies(And(calm(s),s.agreed>0),made(s.file,s.agreed))
D2=lambda s: Implies(And(calm(s),s.offer!=-1,s.offered>0),made(s.file,s.offered))
D3=lambda s: Implies(And(calm(s),s.offer!=-1,s.agreed>0),made(s.offered,s.agreed))
one=lambda s,t: And(Implies(And(s.point!=-1,s.point==t.point),s.agreed==t.agreed),
                    Implies(And(s.offer!=-1,s.offer==t.point),Or(t.agreed==s.offered,t.agreed==0,And(t.agreed==s.agreed,made(s.offered,s.agreed)))))
def alone(L): lap,safe=L; return [('wf',And(wf(lap),wf(safe))),('D1',D1(lap)),('D2',D2(lap)),('D3',And(D3(lap),D3(safe)))]
def pair(L,M): return [('one',And(*[one(s,t) for s in L for t in M]))]
# ---- the rules, as in Syncia.tla
OFF=set(); on=lambda r: r not in OFF
def agreed(x,c,first,p): return x.w(agreed=c,point=p,count=If(first,1,x.count+1),offer=IntVal(-1),offered=IntVal(-1),card=BoolVal(False),ask=BoolVal(False))
def settled(x,y): return ite(And(x.offer!=-1,x.offer==y.point),x.w(agreed=y.agreed,ask=And(x.ask,x.offered!=x.file),point=x.offer,count=x.count+1,offer=IntVal(-1),offered=IntVal(-1)),x)
def known(x,y): return And(x.point!=-1,y.point!=-1,x.point==y.point if on('UseCheckpoint') else x.count==y.count)
changed=lambda x: Or(x.file!=x.agreed,And(x.offer!=-1,x.offered!=x.file))
def steps():
    A=(S('A'),S('As')); B=(S('B'),S('Bs')); v=Int('v'); flag=Bool('flag'); T=[]
    dur=lambda new,old: (new,new if on('Harden') else old[1])
    # one laptop
    new=A[0].w(file=v); T.append(('edit',[v>0,anc(v,A[0].file)],[(new,A[1])],None))
    T.append(('delete',[A[0].file!=0,gone(A[0].file)],[(A[0].w(file=IntVal(0)),A[1])],None))
    T.append(('restore / shorten the list',[],[(A[0],A[0])],None))
    l=A[0].w(agreed=IntVal(-1),point=IntVal(-1),count=IntVal(0),offer=IntVal(-1),offered=IntVal(-1),card=BoolVal(False),ask=BoolVal(False)); T.append(('database lost',[],[(l,l)],None))
    for r in (0,1):
        for f in (0,1):
            x=A[r]; fl=A[f].file; should=If(x.offer!=-1,x.offered,x.agreed)
            y=x.w(file=fl,ask=Or(x.ask,Or(fl!=should,And(fl==0,x.agreed>0))) if on('Doubt') else x.ask); T.append((f'power cut, records {"now" if r==0 else "flushed"}, file {"now" if f==0 else "flushed"}',[],[(y,y)],None))
    # both, A leads
    for lead in (0,1):
        P,Q=(A,B) if lead==0 else (B,A)
        s0=settled(A[0],B[0]); s1=settled(B[0],s0); x,y=(s0,s1) if lead==0 else (s1,s0); p=nxt; q=Or(x.card,y.card,x.ask,y.ask); K=known(x,y); order=lambda m,n:[m,n] if lead==0 else [n,m]
        def lostsafe(s,old): return (s,s.w(file=old[1].file))
        T.append(('same',[x.file==y.file],order(dur(agreed(x,x.file,Not(K),p),P),dur(agreed(y,x.file,Not(K),p),Q)),None))
        lx=x.w(offer=p,offered=x.file); T.append(('same, answer lost',[x.file==y.file],order(lostsafe(lx,P),lostsafe(agreed(y,x.file,Not(K),p),Q) if False else dur(agreed(y,x.file,Not(K),p),Q)),None))
        T.append(('question',[],order(dur(x.w(card=BoolVal(True),ask=BoolVal(False)),P),dur(y.w(card=BoolVal(True),ask=BoolVal(False)),Q)),None))
        for s,(X,Y,PX,PY) in enumerate([(x,y,P,Q),(y,x,Q,P)]):
            back=(lambda m,n: order(m,n)) if s==0 else (lambda m,n: order(n,m))
            for first in (False,True):
                g=[x.file!=y.file]+([Y.file==0,X.file!=0,Not(q)] if first else [K,Not(q),changed(X),Not(changed(Y)),(If(X.agreed==-1,0,X.agreed)==Y.file) if on('UseBase') else True])
                goal=Implies(Y.file>0,made(X.file,Y.file)); fi=BoolVal(first)
                for lost in (False,True):
                    lo=X.w(offer=p,offered=X.file); n=('first copy' if first else 'landing')+(', answer lost' if lost else '')
                    tk=agreed(Y,X.file,fi,p).w(file=X.file)
                    T.append((n,g,back(lostsafe(lo,PX) if lost else dur(agreed(X,X.file,fi,p),PX),dur(tk,PY)),goal))
                    cc=IntVal(0) if first else X.agreed
                    T.append((n+', file in use',g,back(lostsafe(lo,PX) if lost else dur(agreed(X,cc,fi,p),PX),dur(agreed(Y,cc,fi,p),PY)),None))
        for w in (x,y):   # `Choose` works on the two laptops as they are
            X=P[0] if w is x else Q[0]
            T.append(('decision',[P[0].card,Q[0].card],order(*[dur(agreed(o[0],X.file,BoolVal(False),p).w(file=X.file),o) for o in (P,Q)]),None))
    return A,B,T
possible={}
def prove(verbose=True):
    A,B,T=steps(); Z=(S('Z'),S('Zs')); t0=time.time(); bad=[]; n=0
    hyp=AX+[f for L in (A,B,Z) for _,f in alone(L)]+[f for L in (A,B,Z) for M in (A,B,Z) for _,f in pair(L,M)]
    inc=lambda e: substitute(e,(nxt,nxt+1))      # a step may use up one checkpoint number
    for name,guard,news,goal in T:
        s=Solver(); s.set('timeout',5000); s.add(hyp+[g for g in guard if g is not True]); r=s.check(); possible[str(r)]=possible.get(str(r),0)+1
        obs=[(k,inc(f)) for L in news for k,f in alone(L) if k=='wf']+[(k,f) for L in news for k,f in alone(L) if k!='wf']
        olds=[Z]+([B] if len(news)==1 else [])
        # wf of new states: new ones may carry the number nxt
        obs=[]
        for L in news:
            for k,f in alone(L): obs.append((k,f if k!='wf' else And(*[wf2(s) for s in L])))
            for M in [Z,A,B]+news: obs+=pair(L,M)+pair(M,L)
        if goal is not None: obs.append(('THEOREM',goal))
        for k,f in obs:
            n+=1; s=Solver(); s.set('timeout',20000); s.add(hyp+[g for g in guard if g is not True]+[Not(f)]); r=s.check()
            if r!=unsat: bad.append((name,k,str(r)))
    print(('rules switched off: '+','.join(OFF)) if OFF else 'all rules on',f'| {len(T)} kinds of steps, {n} obligations, {time.time()-t0:.1f}s |','PROVED' if not bad else f'NOT proved: {sorted(set(bad))[:6]}')
def wf2(s): return And(s.file>=0,s.agreed>=-1,s.point>=-1,s.point<nxt+1,s.offer>=-1,s.offer<nxt+1,s.offered>=-1,(s.point==-1)==(s.agreed==-1),Implies(s.offer!=-1,s.offered>=0))
def start():
    ok=[]
    for there in (0,1):
        s=S(file=IntVal(there),agreed=IntVal(there),point=IntVal(0),count=IntVal(0),offer=IntVal(-1),offered=IntVal(-1),card=BoolVal(False),ask=BoolVal(False)); L=(s,s)
        q=Solver(); q.add(AX+[Not(And(*[f for _,f in alone(L)+pair(L,L)]))]); ok.append(q.check()==unsat)
    print('start state:',ok)

OFF.update(x for x in (sys.argv[1] if len(sys.argv)>1 else "").split(",") if x); start(); prove(); print('steps that can happen at all:',possible)
