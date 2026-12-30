"""Second induction proof (Z3) for the rules of verify/tla/Syncia.tla, for any number of events: a deleted file stays deleted.
Theorem: when a file is put where there is none, it does not stand for a text whose deletion the receiver knows. It may if
its own history includes that deletion: somebody made the file again, or a person decided for it.
Not a deletion any more: one whose note a power cut took before it was flushed (Syncia.tla: "counts as undone").

Everything is said about ONE text q and ONE checkpoint p, both arbitrary, so the claims need no quantifiers. For a state:
al: it stands for q; dn: its history includes the deletion of q; ch: p is in its chain. For the pair (p, q):
K, D: al and dn of each laptop right after p; L: the laptop that did not get the answer of p; aft: q was made after p;
by1: laptop 1 made q; Z: at p both agreed on "no file". DP: at p nobody stood for q and somebody knew its deletion."""
import sys,time
from z3 import *
F=dict(file=IntSort(),agreed=IntSort(),point=IntSort(),count=IntSort(),offer=IntSort(),offered=IntSort(),card=BoolSort(),ask=BoolSort(),past=BoolSort(),ch=BoolSort(),al=BoolSort(),wk=BoolSort(),dn=BoolSort())
class S:
    def __init__(s,n=None,**k): s.d=k if n is None else {f:Const(f'{n}.{f}',t) for f,t in F.items()}
    def __getattr__(s,k): return s.d[k]
    def w(s,**k): return S(**{**s.d,**k})
def ite(c,x,y): return S(**{f:If(c,x.d[f],y.d[f]) for f in F})
class G:      # about (p, q)
    def __init__(g,**k): g.__dict__.update(k)
p,nxt=Ints('p nxt'); T_,F_=BoolVal(True),BoolVal(False); NO=IntVal(-1)
g0=G(K=(Bool('K0'),Bool('K1')),D=(Bool('D0'),Bool('D1')),W=(Bool('W0'),Bool('W1')),L=(Bool('L0'),Bool('L1')),aft=Bool('aft'),by1=Bool('by1'),Z=Bool('Z'),nxt=nxt)
OFF=set(); on=lambda r: r not in OFF
calm=lambda s: And(Not(s.ask),Not(s.card))
trusted=lambda s: And(Not(s.card),Or(Not(s.ask),And(s.offer!=-1,s.offered==s.file)))      # settling clears that doubt
own=lambda g,l: And(g.aft,g.by1 if l else Not(g.by1))      # laptop l made q after p
def DP(g): return And(Not(g.K[0]),Not(g.K[1]),Or(*g.D))
def about(g): return [('p',And(g.nxt>=1,Implies(Or(p>=g.nxt,g.aft),Not(Or(*g.K,*g.D,*g.W))),Implies(p>=g.nxt,Not(Or(*g.L))),Not(And(*g.L)),*[Not(And(g.K[l],Or(g.D[l],g.W[l]))) for l in (0,1)],
    Implies(g.Z,And(Not(And(*g.K)),Not(And(g.K[0],Or(g.D[1],g.W[1]))),Not(And(g.K[1],Or(g.D[0],g.W[0])))))))]
def inv(g,s,l):
    at=lambda n: And(p>=0,n==p); knew=Or(g.K[l],g.D[l],g.W[l],own(g,l)); had=Or(g.K[l],own(g,l))
    return [('wf',And(s.file>=0,s.agreed>=-1,s.point>=-1,s.point<g.nxt,s.offer>=-1,s.offer<g.nxt,s.offered>=-1,(s.point==-1)==(s.agreed==-1),Implies(s.offer!=-1,s.offered>=0),Implies(s.ch,And(p>=0,p<g.nxt)),Implies(s.file==0,Not(Or(s.al,s.wk))),Not(And(Or(s.al,s.wk),s.dn)),Not(And(s.al,s.wk)),Implies(at(s.offer),g.L[l]))),
     ('agree',Implies(at(s.point),(s.agreed==0)==g.Z)),
     ('knew at p',Implies(And(Or(at(s.point),at(s.offer)),Or(s.al,s.wk,s.dn)),knew)),
     ('had at p',Implies(And(Or(at(s.point),at(s.offer)),trusted(s),s.al),had)),
     ('X chain',Implies(And(s.ch,s.al,DP(g)),And(g.L[l],Not(trusted(s))))),
     ('Y chain',Implies(And(s.ch,Not(s.past),s.agreed<=0,s.dn),DP(g))),
     ('Y offer',Implies(And(at(s.offer),Not(s.past),s.agreed<=0,g.Z,s.dn),DP(g)))]
def cut(L,r,f):      # the power goes: records and file each as they are now (0) or as they were flushed (1)
    a,saf=L; x,fl=L[r],L[f]; should=If(x.offer!=-1,x.offered,x.agreed); undone=And(a.past,Not(x.past))      # the note of a deletion is lost
    return x.w(file=fl.file,al=fl.al,wk=fl.wk,dn=If(undone,saf.dn,If(And(fl.file==0,a.file==0),a.dn,fl.dn)),ask=Or(x.ask,Or(fl.file!=should,And(fl.file==0,x.agreed>0))) if on('Doubt') else x.ask)
def laptop(g,L,l):
    a,saf=L; out=inv(g,a,l)+[('link',And(*[a.d[k]==saf.d[k] for k in 'agreed point count offer offered card ask ch'.split()],Implies(saf.past,a.past),Implies(saf.dn,a.dn),Implies(Or(saf.al,saf.wk),Or(a.al,a.wk,a.dn)),Implies(And(a.file==saf.file,a.file>0),And(a.al==saf.al,a.wk==saf.wk,a.dn==saf.dn)),Implies(saf.file==0,Not(Or(saf.al,saf.wk))),Not(And(Or(saf.al,saf.wk),saf.dn)),Not(And(saf.al,saf.wk))))]
    return out+[(k+' after a cut',f) for r,q in ((0,0),(0,1),(1,0),(1,1)) for k,f in inv(g,cut(L,r,q),l)]
listed=lambda x,c: Or(x.past,And(x.agreed>0,x.agreed!=c))
def agreed(x,c,first,g): return x.w(agreed=c,point=g.nxt,count=If(first,1,x.count+1),offer=NO,offered=NO,card=F_,ask=F_,past=listed(x,c),ch=Or(x.ch,p==g.nxt))
def merged(x,y,c): return x.w(past=Or(x.past,listed(y,c)),ch=And(x.ch,y.ch)) if on('Merge') else x
def settled(x,y):
    m=merged(x,y,x.offered)
    return ite(And(x.offer!=-1,x.offer==y.point),m.w(agreed=y.agreed,ask=And(x.ask,x.offered!=x.file),point=x.offer,count=x.count+1,offer=NO,offered=NO,past=listed(m,y.agreed),ch=Or(m.ch,p==x.offer)),x)
def known(x,y): return And(x.point!=-1,y.point!=-1,x.point==y.point if on('UseCheckpoint') else x.count==y.count)
changed=lambda x: Or(x.file!=x.agreed,And(x.offer!=-1,x.offered!=x.file))
def join(x,y,f,decided=False):      # equal files, or a decision. What was doubted or asked about counts as made again (wk)
    dn=Or(x.dn,y.dn); any_=Or(x.al,y.al,x.wk,y.wk); al=F_ if decided else Or(And(trusted(x),x.al),And(trusted(y),y.al))
    return dict(al=And(f!=0,al,Not(dn)),wk=And(f!=0,any_,Not(al),Not(dn)),dn=Or(dn,And(f==0,any_)))
def again(s,x): return s.w(al=And(s.al,trusted(x)),wk=Or(s.wk,And(s.al,Not(trusted(x)))))
def event(g,s0,s1,c,lost):      # a new checkpoint; s0, s1: the laptops right after it; lost: the laptop that got no answer
    n=p==g.nxt
    return G(K=(If(n,s0.al,g.K[0]),If(n,s1.al,g.K[1])),D=(If(n,s0.dn,g.D[0]),If(n,s1.dn,g.D[1])),W=(If(n,s0.wk,g.W[0]),If(n,s1.wk,g.W[1])),L=tuple(If(n,BoolVal(lost==i),g.L[i]) for i in (0,1)),aft=And(g.aft,Not(n)),by1=g.by1,Z=If(n,c==0,g.Z),nxt=g.nxt+1)
def steps(l=0):
    """Steps of laptop l alone, and of both."""
    A=(S('A'),S('As')); B=(S('B'),S('Bs')); out=[]; a,saf=A
    one=lambda n,gd,new,g=g0: out.append((n,gd,[(l,new)],g,None))
    dur=lambda new,old: (new,new if on('Harden') else old[1])
    v=Int('v'); isq=Bool('q is this text')
    everyone=(*A,*B,S('Z'),S('Zs')); nobody=[Implies(isq,And(*[Not(Or(s.al,s.wk,s.dn)) for s in everyone],Not(Or(*g0.K,*g0.D,*g0.W)))),*[And(v!=s.file,v!=s.agreed,v!=s.offered) for s in everyone]]      # a save makes a new text
    g=G(K=g0.K,D=g0.D,W=g0.W,L=g0.L,aft=If(isq,p<nxt,g0.aft),by1=If(isq,BoolVal(l==1),g0.by1),Z=g0.Z,nxt=nxt)
    one('save',[v>0]+nobody,(a.w(file=v,al=Or(isq,a.al)),saf),g)
    one('delete',[a.file!=0],(a.w(file=IntVal(0),al=F_,wk=F_,dn=Or(a.dn,a.al,a.wk),past=Or(a.past,a.file!=a.agreed) if on('NoteLocal') else a.past),saf))
    one('restore',[],(a,a))
    d=a.w(agreed=NO,point=NO,count=IntVal(0),offer=NO,offered=NO,card=F_,ask=F_,past=F_,ch=F_); one('database lost',[],(d,d))
    pr=a.w(past=F_,ch=F_ if on('NoteLocal') else p==a.point); one('list shortened',[a.past,a.point!=-1]+([a.offer==-1] if on('PruneOpen') else []),(pr,pr))
    for r in (0,1):
        for f in (0,1):
            y=cut(A,r,f)
            one(f'power cut, records {["now","flushed"][r]}, file {["now","flushed"][f]}',[],(y,y))
    P,Q=A,B; s0=settled(A[0] if l==0 else B[0],B[0] if l==0 else A[0]); s1=settled(B[0] if l==0 else A[0],s0); x,y=(s0,s1) if l==0 else (s1,s0); q=Or(x.card,y.card,x.ask,y.ask); K=known(x,y)
    def both(n,gd,sa,sb,g,goal=None): out.append((n,gd,[(l,sa),(1-l,sb)],g,goal))
    ev=lambda s,t,c,lost=False: event(g0,s,t,c,l if lost else None) if l==0 else event(g0,t,s,c,l if lost else None)
    lostsafe=lambda s,old: (s,s.w(file=old[1].file,al=old[1].al,wk=old[1].wk,dn=old[1].dn))
    fi=Not(K); j=join(x,y,x.file); ax=agreed(merged(x,y,x.file),x.file,fi,g0).w(**j); ay=agreed(merged(y,x,x.file),x.file,fi,g0).w(**j)
    both('same',[x.file==y.file],dur(ax,P),dur(ay,Q),ev(ax,ay,x.file))
    lx=x.w(offer=nxt,offered=x.file); lq=again(lx,x); ls=lostsafe(lx,P)[1]; lh=again(ls,x); both('same, answer lost',[x.file==y.file],(lq,ite(ls.file==lx.file,lh,ls)),dur(ay,Q),ev(lq,ay,x.file,True))
    both('question',[],dur(x.w(card=T_,ask=F_),P),dur(y.w(card=T_,ask=F_),Q),g0)
    for first in (False,True):
        gd=[x.file!=y.file]+([y.file==0,x.file!=0,Not(q),Not(K),y.agreed<=0,Not(y.past),x.ch,y.ch] if first else [K,Not(q),changed(x),Not(changed(y))]+([If(x.agreed==-1,0,x.agreed)==y.file] if on('UseBase') else []))
        # first copy: p IS a checkpoint that both chains have (the claim must hold for each p, so also for that one)
        goal=Implies(y.file==0,Not(And(x.al,y.dn))); f1=BoolVal(first)
        out.append(('THEOREM, first copy' if first else 'THEOREM, landing',gd+([] if first else [p==x.point]),[],g0,goal))
        gd2=[z for z in gd if not (first and (z is x.ch or z is y.ch))]      # for the other claims p is any checkpoint
        safe_=[Implies(y.file==0,Not(And(x.al,y.dn)))]      # just proved, for this q
        for lost in (0,1):
            for busy in (0,1):
                c=(IntVal(0) if first else x.agreed) if busy else x.file
                tk=agreed(merged(y,x,x.file),c,f1,g0); tk=tk if busy else tk.w(file=x.file,al=x.al,wk=x.wk,dn=x.dn)
                sn=lx if lost else agreed(merged(x,y,x.file),c,f1,g0)
                both(('first copy' if first else 'landing')+', file in use'*busy+', answer lost'*lost,gd2+safe_,lostsafe(sn,P) if lost else dur(sn,P),dur(tk,Q),ev(sn,tk,c,bool(lost)))
    a0,b0=P[0],Q[0]; j=join(a0,b0,a0.file,True)
    da,db=[agreed(merged(m,n,a0.file),a0.file,F_,g0) for m,n in ((a0,b0),(b0,a0))]; da,db=[z.w(file=a0.file,past=Or(z.past,a0.file==0),**j) for z in (da,db)]
    both('decision',[a0.card,b0.card],dur(da,P),dur(db,Q),ev(da,db,a0.file))
    return A,B,out
def prove():
    t0=time.time(); bad={}; n=0; possible=0; kinds=0
    for l in (0,1):
        A,B,T=steps(l); Zs=[(m,(S('Z'),S('Zs'))) for m in (0,1)]
        base=[f for _,f in about(g0)]+[f for L,m in ((A,l),(B,1-l)) for _,f in laptop(g0,L,m)]
        for name,guard,news,g,goal in T:
            kinds+=1; s=Solver(); s.add(base+guard); possible+=s.check()==sat
            obs=[(k,f,[]) for k,f in about(g)] if goal is None else [('goal',goal,[])]
            obs+=[(k,f,[]) for m,L in news for k,f in laptop(g,L,m)]
            if goal is None: obs+=[(k+' (others)',f,[h for _,h in inv(g0,L[0],m)]) for m,L in Zs for k,f in inv(g,L[0],m)]
            for k,f,h in obs:
                n+=1; s=Solver(); s.set('timeout',10000); s.add(base+guard+h+[Not(f)]); r=s.check()
                if r!=unsat: bad.setdefault(name,set()).add(k)
    print('off: '+(','.join(OFF) or 'nothing'),f'| {kinds} kinds of steps, {possible} possible, {n} claims, {time.time()-t0:.1f}s |','PROVED' if not bad else 'NOT proved'); return bad
def start():
    ok=[]
    for there in (0,1):
        al=Bool('q0'); s=S(file=IntVal(there),agreed=IntVal(there),point=IntVal(0),count=IntVal(0),offer=NO,offered=NO,card=F_,ask=F_,past=F_,ch=p==0,al=al,wk=F_,dn=F_)
        g=G(K=(And(p==0,al),)*2,D=(F_,F_),W=(F_,F_),L=(F_,F_),aft=g0.aft,by1=g0.by1,Z=If(p==0,there==0,g0.Z),nxt=IntVal(1))
        for l in (0,1):
            q=Solver(); q.add(Implies(al,And(there==1,Not(g.aft))),Implies(p>=1,Not(g.aft)),Implies(p>=1,Not(g.Z)),Not(And(*[f for _,f in about(g)+laptop(g,(s,s),l)]))); ok.append(q.check()==unsat)
    return all(ok)
if __name__=='__main__':
    OFF.update(x for x in (sys.argv[1] if len(sys.argv)>1 else '').split(',') if x)
    print('start:',start()); 
    for k,v in prove().items(): print('   ',k,sorted(v))
