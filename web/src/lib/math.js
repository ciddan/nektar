// LaTeX to MathML, drawn by the browser itself: carried over unchanged from colibri's page
// (ui/index.html, Apache-2.0). Plain JS on purpose: its types are in math.d.ts.
import { esc } from './util'

/* ================================================= math: LaTeX to MathML, drawn by the browser itself
   Models write math as LaTeX. Each formula is cut out of the text before the markdown escapes it,
   turned into MathML here and put back last, so the escaping of the page is unchanged. Every
   character of a formula goes through esc(); an attribute is never taken from the text but for a
   color name that passes a pattern. A formula this cannot read stays as the text it was. */
const TEXT_SYMS=s=>{const o={};const a=s.trim().split(/\s+/);for(let k=0;k<a.length;k+=2)o[a[k]]=a[k+1];return o};
const TX={
  greek:TEXT_SYMS('alpha α beta β gamma γ delta δ epsilon ϵ varepsilon ε zeta ζ eta η theta θ vartheta ϑ iota ι kappa κ varkappa ϰ lambda λ mu μ nu ν xi ξ omicron ο pi π varpi ϖ rho ρ varrho ϱ sigma σ varsigma ς tau τ upsilon υ phi ϕ varphi φ chi χ psi ψ omega ω digamma ϝ'),
  Greek:TEXT_SYMS('Gamma Γ Delta Δ Theta Θ Lambda Λ Xi Ξ Pi Π Sigma Σ Upsilon Υ Phi Φ Psi Ψ Omega Ω'),
  ord:TEXT_SYMS('infty ∞ partial ∂ nabla ∇ emptyset ∅ varnothing ∅ hbar ℏ hslash ℏ ell ℓ Re ℜ Im ℑ aleph ℵ beth ℶ gimel ℷ wp ℘ imath ı jmath ȷ top ⊤ bot ⊥ angle ∠ measuredangle ∡ triangle △ Box □ square □ blacksquare ■ Diamond ◇ lozenge ◊ clubsuit ♣ diamondsuit ♢ heartsuit ♡ spadesuit ♠ flat ♭ sharp ♯ natural ♮ prime ′ backprime ‵ degree ° checkmark ✓ S § P ¶ mho ℧ eth ð complement ∁ copyright © pounds £ yen ¥ euro €'),
  bin:TEXT_SYMS('pm ± mp ∓ times × div ÷ cdot ⋅ ast ∗ star ⋆ circ ∘ bullet ∙ oplus ⊕ ominus ⊖ otimes ⊗ oslash ⊘ odot ⊙ circledast ⊛ circledcirc ⊚ boxplus ⊞ boxminus ⊟ boxtimes ⊠ cap ∩ cup ∪ sqcap ⊓ sqcup ⊔ vee ∨ lor ∨ wedge ∧ land ∧ setminus ∖ smallsetminus ∖ wr ≀ amalg ⨿ uplus ⊎ dagger † ddagger ‡ lhd ⊲ rhd ⊳ unlhd ⊴ unrhd ⊵ triangleleft ◃ triangleright ▹ bigtriangleup △ bigtriangledown ▽ ltimes ⋉ rtimes ⋊ dotplus ∔ divideontimes ⋇ centerdot ⋅ intercal ⊺ diamond ⋄'),
  rel:TEXT_SYMS('le ≤ leq ≤ ge ≥ geq ≥ leqslant ⩽ geqslant ⩾ ne ≠ neq ≠ ll ≪ gg ≫ lll ⋘ ggg ⋙ equiv ≡ approx ≈ approxeq ≊ sim ∼ simeq ≃ cong ≅ propto ∝ varpropto ∝ asymp ≍ doteq ≐ prec ≺ succ ≻ preceq ⪯ succeq ⪰ subset ⊂ supset ⊃ subseteq ⊆ supseteq ⊇ subsetneq ⊊ supsetneq ⊋ nsubseteq ⊈ nsupseteq ⊉ sqsubset ⊏ sqsupset ⊐ sqsubseteq ⊑ sqsupseteq ⊒ in ∈ ni ∋ owns ∋ notin ∉ vdash ⊢ dashv ⊣ models ⊨ vDash ⊨ Vdash ⊩ perp ⊥ mid ∣ nmid ∤ parallel ∥ nparallel ∦ shortmid ∣ bowtie ⋈ Join ⋈ smile ⌣ frown ⌢ coloneqq ≔ coloneq ≔ eqqcolon ≕ triangleq ≜ lesssim ≲ gtrsim ≳ lessapprox ⪅ gtrapprox ⪆ nleq ≰ ngeq ≱ nless ≮ ngtr ≯ nsim ≁ ncong ≇ nequiv ≢ lessgtr ≶ gtrless ≷ eqsim ≂ backsim ∽ thicksim ∼ thickapprox ≈ bumpeq ≏ circeq ≗ trianglelefteq ⊴ trianglerighteq ⊵ vartriangleleft ⊲ vartriangleright ⊳ therefore ∴ because ∵ to → rightarrow → leftarrow ← gets ← leftrightarrow ↔ Rightarrow ⇒ Leftarrow ⇐ Leftrightarrow ⇔ implies ⟹ impliedby ⟸ iff ⟺ longrightarrow ⟶ longleftarrow ⟵ longleftrightarrow ⟷ Longrightarrow ⟹ Longleftarrow ⟸ Longleftrightarrow ⟺ mapsto ↦ longmapsto ⟼ hookrightarrow ↪ hookleftarrow ↩ uparrow ↑ downarrow ↓ updownarrow ↕ Uparrow ⇑ Downarrow ⇓ Updownarrow ⇕ nearrow ↗ searrow ↘ swarrow ↙ nwarrow ↖ rightharpoonup ⇀ rightharpoondown ⇁ leftharpoonup ↼ leftharpoondown ↽ rightleftharpoons ⇌ leftrightharpoons ⇋ leftrightarrows ⇆ rightleftarrows ⇄ rightrightarrows ⇉ leftleftarrows ⇇ twoheadrightarrow ↠ twoheadleftarrow ↞ rightsquigarrow ⇝ leadsto ⇝ circlearrowright ↻ circlearrowleft ↺ curvearrowright ↷ curvearrowleft ↶ nrightarrow ↛ nleftarrow ↚ nRightarrow ⇏ nLeftrightarrow ⇎'),
  punct:TEXT_SYMS('ldots … dots … cdots ⋯ vdots ⋮ ddots ⋱ dotsc … dotsb ⋯ dotsm ⋯ dotsi ⋯ dotso … colon : cdotp ⋅ ldotp . neg ¬ lnot ¬ forall ∀ exists ∃ nexists ∄ surd √ lbrace { rbrace } lbrack [ rbrack ] langle ⟨ rangle ⟩ lceil ⌈ rceil ⌉ lfloor ⌊ rfloor ⌋ lvert | rvert | vert | lVert ‖ rVert ‖ Vert ‖ lgroup ⟮ rgroup ⟯'),
  large:TEXT_SYMS('sum ∑ prod ∏ coprod ∐ bigcup ⋃ bigcap ⋂ bigsqcup ⨆ bigvee ⋁ bigwedge ⋀ bigoplus ⨁ bigotimes ⨂ bigodot ⨀ biguplus ⨄'),
  ints:TEXT_SYMS('int ∫ iint ∬ iiint ∭ iiiint ⨌ oint ∮ oiint ∯ oiiint ∰ intop ∫ smallint ∫'),
  // accents: the mark, and whether it spans its base
  acc:TEXT_SYMS('hat ^ check ˇ tilde ~ acute ´ grave ` dot ˙ ddot ¨ dddot ⃛ breve ˘ bar ¯ vec → mathring ˚ widehat ^ widecheck ˇ widetilde ~ overrightarrow → overleftarrow ← overleftrightarrow ↔'),
  delim:TEXT_SYMS('{ { } } | ‖ langle ⟨ rangle ⟩ lbrace { rbrace } lbrack [ rbrack ] lvert | rvert | vert | Vert ‖ lVert ‖ rVert ‖ lfloor ⌊ rfloor ⌋ lceil ⌈ rceil ⌉ uparrow ↑ downarrow ↓ updownarrow ↕ Uparrow ⇑ Downarrow ⇓ Updownarrow ⇕ lgroup ⟮ rgroup ⟯ lmoustache ⎰ rmoustache ⎱'),
};
TX.delim.backslash='\\';TX.punct.backslash='\\';
const TX_FN=new Set('arccos arcsin arctan arccot arcsec arccsc arg cos cosh cot coth csc csch deg dim exp hom ker lg ln log sec sech sin sinh tan tanh sgn'.split(' '));
const TX_FNLIM={det:'det',gcd:'gcd',lcm:'lcm',inf:'inf',lim:'lim',liminf:'lim inf',limsup:'lim sup',max:'max',min:'min',Pr:'Pr',sup:'sup',argmax:'arg max',argmin:'arg min',injlim:'inj lim',projlim:'proj lim'};
const TX_WIDE=new Set(['widehat','widecheck','widetilde','overrightarrow','overleftarrow','overleftrightarrow']);
const TX_SPACE={',':.1667,':':.2222,'>':.2222,';':.2778,' ':.333,quad:1,qquad:2,enspace:.5,thinspace:.1667,medspace:.2222,thickspace:.2778,enskip:.5};
const TX_FONT={mathbf:'bf',mathit:'it',mathbfit:'bfit',boldsymbol:'bfit',bm:'bfit',mathcal:'cal',mathscr:'cal',mathbb:'bb',Bbb:'bb',mathfrak:'frak',mathsf:'sf',mathbfsf:'sfbf',mathtt:'tt',mathrm:'rm',mathup:'rm',mathnormal:''};
const TX_BIG={big:1.2,Big:1.623,bigg:2.047,Bigg:2.470};
const TX_NOT={'=':'≠','∈':'∉','≡':'≢','<':'≮','>':'≯','≤':'≰','≥':'≱','⊂':'⊄','⊃':'⊅','⊆':'⊈','⊇':'⊉','∼':'≁','≅':'≇','≈':'≉','∣':'∤','∥':'∦','∃':'∄','→':'↛','←':'↚','⇒':'⇏','⇔':'⇎'};
// Unicode's mathematical letters: capitals, small letters, digits (0 = none) a style; the letters
// that were in Unicode before (ℝ, ℋ, ...) stand where the block leaves a hole
const TX_MAP={bf:[0x1D400,0x1D41A,0x1D7CE],it:[0x1D434,0x1D44E,0],bfit:[0x1D468,0x1D482,0x1D7CE],cal:[0x1D49C,0x1D4B6,0],bb:[0x1D538,0x1D552,0x1D7D8],frak:[0x1D504,0x1D51E,0],sf:[0x1D5A0,0x1D5BA,0x1D7E2],sfbf:[0x1D5D4,0x1D5EE,0x1D7EC],tt:[0x1D670,0x1D68A,0x1D7F6]};
const TX_HOLE={it:{h:'ℎ'},cal:{B:'ℬ',E:'ℰ',F:'ℱ',H:'ℋ',I:'ℐ',L:'ℒ',M:'ℳ',R:'ℛ',e:'ℯ',g:'ℊ',o:'ℴ'},frak:{C:'ℭ',H:'ℌ',I:'ℑ',R:'ℜ',Z:'ℨ'},bb:{C:'ℂ',H:'ℍ',N:'ℕ',P:'ℙ',Q:'ℚ',R:'ℝ',Z:'ℤ'}};
function texStyled(c,f){const m=TX_MAP[f];if(!m)return c;const h=TX_HOLE[f];if(h&&h[c])return h[c];const k=c.charCodeAt(0);
  if(k>=65&&k<=90)return String.fromCodePoint(m[0]+k-65);if(k>=97&&k<=122)return String.fromCodePoint(m[1]+k-97);
  if(k>=48&&k<=57&&m[2])return String.fromCodePoint(m[2]+k-48);
  if(f==='bf'||f==='bfit'){if(k>=0x391&&k<=0x3A9)return String.fromCodePoint((f==='bf'?0x1D6A8:0x1D71C)+k-0x391);if(k>=0x3B1&&k<=0x3C9)return String.fromCodePoint((f==='bf'?0x1D6C2:0x1D736)+k-0x3B1)}
  return c}
const TX_FENCE=new Set('()[]{}|‖⟨⟩⌈⌉⌊⌋/\\↑↓↕⇑⇓⇕⟮⟯');
const TX_RELCH=new Set('=<>:'+Object.values(TX.rel).join(''));
const TX_BINCH=new Set('+−*×÷⋅±∓'+Object.values(TX.bin).join(''));

function texMath(src){let i=0,depth=0,font='';const n=src.length,E=esc;
  const bad=()=>{throw new Error('tex')};
  const ws=()=>{while(i<n&&/\s/.test(src[i]))i++};
  const row=l=>l.length===1?l[0].h:`<mrow>${l.map(a=>a.h).join('')}</mrow>`;
  const at=(h,k)=>({h,k:k||'ord'});
  const space=em=>at(`<mspace width="${em}em"></mspace>`,'sp');
  const mo=(c,attrs)=>`<mo${attrs||''}>${E(c)}</mo>`;
  // TeX's classes for what the browser would space as an operator: a bar opens or closes (list()
  // counts them), dots are inner, ! and ? close, so -1 in "|x| - 1" and "n! - 1" is a subtraction
  const tight=' lspace="0" rspace="0"';
  const opAtom=c=>c==='|'||c==='‖'?at(mo(c,' stretchy="false"'+tight),'bar'+c)
    :'…⋯⋮⋱'.includes(c)?at(mo(c,tight),'inner'):c==='!'||c==='?'?at(mo(c,tight),'close')
    :at(mo(c,TX_FENCE.has(c)?' stretchy="false"':''),TX_RELCH.has(c)?'rel':TX_BINCH.has(c)?'bin':'([{⟨⌈⌊⟮'.includes(c)?'open':')]}⟩⌉⌋⟯'.includes(c)?'close':c===','||c===';'?'punct':'op');
  const letter=c=>{if(font==='rm')return `<mi mathvariant="normal">${E(c)}</mi>`;
    if(font){const s=texStyled(c,font);if(s!==c)return `<mi>${s}</mi>`;
      if(font==='bf'||font==='bfit'||font==='sfbf')return `<mi style="font-weight:bold">${E(c)}</mi>`}
    return `<mi>${E(c)}</mi>`};
  const name=()=>{i++;if(/[a-zA-Z]/.test(src[i]||'')){const s=i;while(i<n&&/[a-zA-Z]/.test(src[i]))i++;return src.slice(s,i)}if(i>=n)bad();return src[i++]};
  const peekName=()=>{const s=i,k=name();i=s;return k};
  const isCmd=k=>src[i]==='\\'&&peekName()===k;
  const expect=c=>{ws();if(src[i]!==c)bad();i++};
  // a braced argument as raw text (or one character)
  const raw=()=>{ws();if(src[i]!=='{'){if(i>=n)bad();if(src[i]==='\\'){const s=i;name();return src.slice(s,i)}return src[i++]}
    let d=0;const s=++i;for(;i<n;i++){if(src[i]==='\\'){i++;continue}if(src[i]==='{')d++;else if(src[i]==='}'){if(!d)break;d--}}
    if(i>=n)bad();return src.slice(s,i++)};
  const optional=()=>{ws();if(src[i]!=='[')return null;let d=0;const s=++i;
    for(;i<n;i++){if(src[i]==='\\'){i++;continue}if(src[i]==='{')d++;else if(src[i]==='}')d--;else if(src[i]===']'&&!d)break}
    if(i>=n)bad();return src.slice(s,i++)};
  const sub=t=>{try{return texMath(t)}catch(e){return `<mtext>${E(t)}</mtext>`}};
  const textNode=(t,style)=>{const st=style?` style="${style}"`:'',h=[];let buf='';
    const flush=()=>{if(buf)h.push(`<mtext${st}>${E(buf.replace(/---/g,'—').replace(/--/g,'–').replace(/``|''/g,'"').replace(/ /g,'\u00a0'))}</mtext>`);buf=''};
    for(let j=0;j<t.length;j++){const c=t[j];
      if(c==='\\'){const d=t[j+1]||'';if('%&$#_{} '.includes(d)&&d){buf+=d;j++;continue}
        const m=/^[a-zA-Z]+/.exec(t.slice(j+1));if(m){j+=m[0].length;const w=m[0];buf+=TX.punct[w]||TX.ord[w]||TX.greek[w]||TX.Greek[w]||TX.bin[w]||TX.rel[w]||'';continue}
        buf+=d;j++;continue}
      if(c==='{'||c==='}')continue;
      if(c==='~'){buf+='\u00a0';continue}
      if(c==='$'){let e=j+1;while(e<t.length&&(t[e]!=='$'||t[e-1]==='\\'))e++;if(e<t.length&&e>j+1){flush();h.push(sub(t.slice(j+1,e)));j=e;continue}}
      buf+=c}
    flush();if(!h.length)return '<mtext></mtext>';return h.length===1?h[0]:`<mrow>${h.join('')}</mrow>`};
  const color=()=>{const c=raw().trim();return /^(#[0-9a-fA-F]{3,8}|[a-zA-Z]{1,20})$/.test(c)?c:null};
  const delim=()=>{ws();if(i>=n)bad();if(src[i]==='\\'){const k=name();if(TX.delim[k]!==undefined)return TX.delim[k];bad()}
    const c=src[i++];if(c==='.')return '';if(c==='<')return '⟨';if(c==='>')return '⟩';if('()[]|/'.includes(c))return c;bad()};
  const fence=(c,form)=>c?mo(c,` fence="true" form="${form}" stretchy="true"`):'';

  // the argument of ^, _ and of a command: a group, a command, or one character
  function arg(){ws();if(i>=n)bad();const c=src[i];
    if(c==='{'){i++;const l=list();expect('}');return row(l)}
    if(c==='\\'){const a=atom();return a?a.h:'<mrow></mrow>'}
    if(c==='}'||c==='&'||c==='^'||c==='_')bad();
    if(/[0-9]/.test(c)){i++;return `<mn>${font?texStyled(c,font):c}</mn>`}
    return atom().h}

  function scripts(a){let sb=null,lim=null;const sps=[];
    for(;;){ws();
      if(isCmd('limits')){name();lim=true;continue}
      if(isCmd('nolimits')){name();lim=false;continue}
      const c=src[i];
      if(c==="'"){let k=0;while(src[i]==="'"){k++;i++}sps.push(mo(k===1?'′':k===2?'″':k===3?'‴':'′'.repeat(k),' lspace="0" rspace="0"'));continue}
      if(c==='^'){i++;sps.push(arg());continue}
      if(c==='_'){i++;if(sb!==null)bad();sb=arg();continue}
      break}
    const sp=sps.length?(sps.length===1?sps[0]:`<mrow>${sps.join('')}</mrow>`):null;
    if(sb===null&&sp===null)return a;
    const under=lim===true||(lim!==false&&(a.lim||a.brace));
    const h=under?(sb!==null&&sp!==null?`<munderover>${a.h}${sb}${sp}</munderover>`:sb!==null?`<munder>${a.h}${sb}</munder>`:`<mover>${a.h}${sp}</mover>`)
      :(sb!==null&&sp!==null?`<msubsup>${a.h}${sb}${sp}</msubsup>`:sb!==null?`<msub>${a.h}${sb}</msub>`:`<msup>${a.h}${sp}</msup>`);
    return {h,k:a.k,fn:a.fn}}

  // one row of atoms, up to a closing brace, a cell, a line, \end, \right or \middle
  const FRAC={over:['',''],atop:['',''],choose:['(',')'],brace:['{','}'],brack:['[',']']};
  function list(){if(++depth>60)bad();let out=[],num=null,how=null;const bars={};
    for(;;){ws();if(i>=n)break;const c=src[i];
      if(c==='}'||c==='&')break;
      if(c==='\\'){const k=peekName();
        if(k==='\\'||k==='cr'||k==='end'||k==='right'||k==='middle')break;
        if(FRAC[k]&&!num){name();num=out;out=[];how=k;continue}
        if(k==='displaystyle'||k==='textstyle'||k==='scriptstyle'||k==='scriptscriptstyle'){name();const r=list();
          const a=k==='displaystyle'?'displaystyle="true" scriptlevel="0"':k==='textstyle'?'displaystyle="false" scriptlevel="0"':k==='scriptstyle'?'displaystyle="false" scriptlevel="1"':'displaystyle="false" scriptlevel="2"';
          out.push(at(`<mstyle ${a}>${row(r)}</mstyle>`));break}
        if(k==='color'){name();const col=color();const r=list();out.push(at(col?`<mstyle mathcolor="${col}">${row(r)}</mstyle>`:row(r)));break}}
      const a0=atom();if(!a0)continue;const a=scripts(a0);
      if(a.fn){const prev=out[out.length-1];if(prev&&(prev.k==='ord'))out.push(space(.1667));
        out.push(a);ws();out.push(at(mo('\u2061',` lspace="0" rspace="${/^[([]|^\\left|^\\big/.test(src.slice(i,i+6))?0:.1667}em"`),'fa'));continue}
      // a sign after a relation, an operator, an opening fence or a comma: -2 in "= -2" is not a subtraction
      // a bar | opens, the next one closes it: |x| - 1 and |-3|
      if(a.k.startsWith('bar')){const b=a.k.slice(3);bars[b]=(bars[b]||0)+1;a.k=bars[b]%2?'open':'close'}
      const prev=out[out.length-1];
      if(a.k==='bin'&&prev&&/^(rel|bin|open|punct|op|fa)$/.test(prev.k)&&a.h.startsWith('<mo>'))a.h=a.h.replace('<mo>','<mo form="prefix">');
      out.push(a)}
    depth--;
    // dots take a thin space as TeX gives them, but next to a fence, a relation or a sign
    // (whose own space is there) and after a comma
    out.forEach((a,j)=>{if(a.k!=='inner'||!a.h.startsWith('<mo'+tight))return;
      const side=(b,after)=>!b||/^(open|close|bin|rel|sp|fa)$/.test(b.k)||(!after&&b.k==='punct')?0:.1667;
      a.h=a.h.replace(tight,` lspace="${side(out[j-1],false)}em" rspace="${side(out[j+1],true)}em"`)});
    if(num){const f=FRAC[how],fr=`<mfrac${how==='over'?'':' linethickness="0"'}>${row(num)}${row(out)}</mfrac>`;
      return [at(f[0]?`<mrow>${fence(f[0],'prefix')}${fr}${fence(f[1],'postfix')}</mrow>`:fr)]}
    return out}

  // rows of cells, up to \end or the end of the formula
  function rows(){const rs=[];let cells=[],hl=false;
    for(;;){ws();while(isCmd('hline')||isCmd('hdashline')){name();hl=true;ws()}
      cells.push(list());ws();
      if(src[i]==='&'){i++;continue}
      if(isCmd('\\')||isCmd('cr')){name();optional();rs.push({cells,hl});cells=[];hl=false;continue}
      break}
    if(cells.length>1||cells[0].length)rs.push({cells,hl});
    if(!rs.length)rs.push({cells:[[]],hl:false});
    return rs}

  function table(rs,kind,spec){
    const cols=Math.max(...rs.map(r=>r.cells.length));const disp=/^(align|aligned|split|gather|gathered|equation|multline|eqnarray|alignat|alignedat|dcases)/.test(kind);
    const al=j=>{if(spec)return spec[j]||'c';if(/^(align|aligned|split|alignat|alignedat)/.test(kind))return j%2?'l':'r';
      if(kind==='eqnarray')return 'rcl'[j]||'l';if(/cases/.test(kind))return 'l';return 'c'};
    const body=rs.map(r=>`<mtr>${Array.from({length:cols},(_,j)=>{let l=r.cells[j]||[];
      const a=al(j),pair=/^(align|aligned|split|alignat|alignedat)/.test(kind);
      if(pair&&j%2&&l.length&&(l[0].k==='rel'||l[0].k==='bin'))l=[at('<mi></mi>')].concat(l);
      let st=`text-align:${a==='l'?'left':a==='r'?'right':'center'}`;
      if(pair)st+=j%2?';padding-left:0':(j?';padding-left:1em;padding-right:0':';padding-right:0');
      if(/cases/.test(kind)&&j)st+=';padding-left:1em';
      if(r.hl)st+=';border-top:1px solid';
      if(spec&&spec.bars&&spec.bars[j])st+=';border-left:1px solid';
      return `<mtd style="${st}">${row(l.length?l:[at('<mrow></mrow>')])}</mtd>`}).join('')}</mtr>`).join('');
    return `<mtable${disp?' displaystyle="true"':''}>${body}</mtable>`}

  function env(){const nm=raw().trim();let spec=null;
    if(nm==='array'||nm==='darray'||nm==='subarray'){const s=raw();spec=[];spec.bars=[];let bar=false;
      for(const c of s.replace(/\{[^}]*\}/g,'')){if(c==='|'){bar=true;continue}if('lcr'.includes(c)){spec.bars[spec.length]=bar;spec.push(c);bar=false}}}
    if(/^(alignat|alignedat)\*?$/.test(nm))raw();
    if(/matrix\*?$/.test(nm))optional();
    const rs=rows();
    if(!isCmd('end'))bad();name();if(raw().trim()!==nm)bad();
    const base=nm.replace(/\*$/,'');
    const D={matrix:['',''],smallmatrix:['',''],pmatrix:['(',')'],bmatrix:['[',']'],Bmatrix:['{','}'],vmatrix:['|','|'],Vmatrix:['‖','‖'],cases:['{',''],dcases:['{',''],rcases:['','}']}[base];
    let t=table(rs,base,spec);if(base==='smallmatrix')t=`<mstyle scriptlevel="1">${t}</mstyle>`;
    if(D&&(D[0]||D[1]))t=`<mrow>${fence(D[0],'prefix')}${t}${fence(D[1],'postfix')}</mrow>`;
    return at(t,'ord')}

  function atom(){ws();if(i>=n)return null;const c=src[i];
    if(c==='{'){i++;const l=list();expect('}');return at(row(l))}
    if(c==='\\')return command();
    if(c==='^'||c==='_')return at('<mrow></mrow>');
    if(c==='~'){i++;return space(.333)}
    if(/[0-9]/.test(c)||(c==='.'&&/[0-9]/.test(src[i+1]||''))){const m=/^[0-9]*(\.[0-9]+)?/.exec(src.slice(i))[0]||c;i+=m.length;
      return at(`<mn>${font?[...m].map(d=>texStyled(d,font)).join(''):m}</mn>`)}
    if(/[a-zA-Z]/.test(c)){i++;return at(letter(c))}
    const cp=src.codePointAt(i),ch=String.fromCodePoint(cp);i+=ch.length;
    if(ch==="'")return at(mo('′'));
    if(/\p{L}/u.test(ch))return at(font?letter(ch):`<mi>${E(ch)}</mi>`);
    if(/\p{N}/u.test(ch))return at(`<mn>${E(ch)}</mn>`);
    if(ch==='-')return opAtom('−');
    if(ch==='*')return opAtom('∗');
    if(ch==='%'||ch==='#')return at(`<mi>${E(ch)}</mi>`);
    return opAtom(ch)}

  function command(){const k=name();
    if(k.length===1&&!/[a-zA-Z]/.test(k)){
      if(TX_SPACE[k])return space(TX_SPACE[k]);
      if(k==='!')return null;
      if(k==='{'||k==='}')return opAtom(k);
      if(k==='|')return opAtom('‖');
      if('#%&$_'.includes(k))return at(`<mi>${E(k)}</mi>`);
      if(k==='/')return null;
      return at(`<mtext class="mathunk">${E('\\'+k)}</mtext>`)}
    if(TX.greek[k]!==undefined)return at(letter(TX.greek[k]));
    if(TX.Greek[k]!==undefined)return at(font==='bf'||font==='bfit'||font==='sfbf'?letter(TX.Greek[k]):`<mi mathvariant="normal">${TX.Greek[k]}</mi>`);
    if(TX.ord[k]!==undefined)return at(`<mi mathvariant="normal">${E(TX.ord[k])}</mi>`);
    if(TX.bin[k]!==undefined)return at(mo(TX.bin[k]),'bin');
    if(TX.rel[k]!==undefined)return at(mo(TX.rel[k],TX_FENCE.has(TX.rel[k])?' stretchy="false"':''),'rel');
    if(k==='lvert'||k==='lVert')return at(mo(TX.punct[k],' stretchy="false"'+tight),'open');
    if(k==='rvert'||k==='rVert')return at(mo(TX.punct[k],' stretchy="false"'+tight),'close');
    if(TX.punct[k]!==undefined)return opAtom(TX.punct[k]);
    if(TX.large[k]!==undefined)return {h:mo(TX.large[k],' largeop="true" movablelimits="true"'),k:'op',lim:true};
    if(TX.ints[k]!==undefined)return at(mo(TX.ints[k],' largeop="true"'),'op');
    if(TX_FN.has(k))return {h:`<mi>${k}</mi>`,k:'op',fn:true};
    if(TX_FNLIM[k]!==undefined)return {h:mo(TX_FNLIM[k],' movablelimits="true" lspace="0" rspace="0"'),k:'op',fn:true,lim:true};
    if(TX_SPACE[k])return space(TX_SPACE[k]);
    if(TX_FONT[k]!==undefined){const old=font;font=TX_FONT[k];const a=arg();font=old;return at(a)}
    if(TX.acc[k]!==undefined){const b=arg(),w=TX_WIDE.has(k);
      return at(`<mover accent="true">${b}${mo(TX.acc[k],w?' stretchy="true"':' stretchy="false"')}</mover>`)}
    if(TX_BIG[k.replace(/[lrm]$/,'')]){const s=TX_BIG[k.replace(/[lrm]$/,'')],d=delim();
      return d?at(mo(d,` minsize="${s}em" maxsize="${s}em" stretchy="true"`),k.endsWith('l')?'open':k.endsWith('r')?'close':'ord'):null}
    switch(k){
      case 'frac':case 'dfrac':case 'tfrac':case 'cfrac':{const a=arg(),b=arg(),f=`<mfrac>${a}${b}</mfrac>`;
        return at(k==='dfrac'||k==='cfrac'?`<mstyle displaystyle="true" scriptlevel="0">${f}</mstyle>`:k==='tfrac'?`<mstyle displaystyle="false">${f}</mstyle>`:f)}
      case 'binom':case 'dbinom':case 'tbinom':{const a=arg(),b=arg(),f=`<mrow>${fence('(','prefix')}<mfrac linethickness="0">${a}${b}</mfrac>${fence(')','postfix')}</mrow>`;
        return at(k==='dbinom'?`<mstyle displaystyle="true">${f}</mstyle>`:k==='tbinom'?`<mstyle displaystyle="false">${f}</mstyle>`:f)}
      case 'sqrt':{const o=optional(),b=arg();return at(o!=null&&o.trim()?`<mroot>${b}${sub(o)}</mroot>`:`<msqrt>${b}</msqrt>`)}
      case 'text':case 'textrm':case 'textnormal':case 'textup':case 'textmd':case 'mbox':case 'hbox':return at(textNode(raw()));
      case 'textbf':return at(textNode(raw(),'font-weight:bold'));
      case 'textit':case 'emph':case 'textsl':return at(textNode(raw(),'font-style:italic'));
      case 'texttt':return at(textNode(raw(),'font-family:monospace'));
      case 'textsf':return at(textNode(raw(),'font-family:sans-serif'));
      case 'operatorname':case 'operatornamewithlimits':{const star=src[i]==='*';if(star)i++;const t=raw().replace(/\\,|\\ |~/g,' ').replace(/[{}\\]/g,'').trim();
        return star||k==='operatornamewithlimits'?{h:mo(t,' movablelimits="true" lspace="0" rspace="0"'),k:'op',fn:true,lim:true}:{h:`<mi${t.length===1?' mathvariant="normal"':''}>${E(t)}</mi>`,k:'op',fn:true}}
      case 'mathop':{const a=arg();return {h:a,k:'op',lim:true}}
      case 'mathrel':return at(arg(),'rel');
      case 'mathbin':return at(arg(),'bin');
      case 'mathord':case 'mathpunct':case 'mathinner':case 'mathopen':case 'mathclose':return at(arg());
      case 'left':{const d=delim();const parts=[fence(d,'prefix')];
        for(;;){parts.push(row(list()));if(isCmd('middle')){name();const m=delim();parts.push(m?mo(m,' fence="true" stretchy="true"'):'');continue}break}
        if(!isCmd('right'))bad();name();const e=delim();parts.push(fence(e,'postfix'));return at(`<mrow>${parts.join('')}</mrow>`,'ord')}
      case 'overline':return at(`<mrow style="border-top:.065em solid;padding-top:.1em">${arg()}</mrow>`);
      case 'underline':return at(`<mrow style="border-bottom:.065em solid;padding-bottom:.1em">${arg()}</mrow>`);
      case 'overbrace':return {h:`<mover>${arg()}${mo('⏞',' stretchy="true"')}</mover>`,k:'ord',brace:true};
      case 'underbrace':return {h:`<munder>${arg()}${mo('⏟',' stretchy="true"')}</munder>`,k:'ord',brace:true};
      case 'overset':case 'stackrel':{const a=arg(),b=arg();return at(`<mover>${b}${a}</mover>`,k==='stackrel'?'rel':'ord')}
      case 'underset':{const a=arg(),b=arg();return at(`<munder>${b}${a}</munder>`)}
      case 'xrightarrow':case 'xleftarrow':case 'xRightarrow':case 'xLeftarrow':case 'xleftrightarrow':case 'xLeftrightarrow':case 'xmapsto':{
        const o=optional(),a=arg(),ar={xrightarrow:'→',xleftarrow:'←',xRightarrow:'⇒',xLeftarrow:'⇐',xleftrightarrow:'↔',xLeftrightarrow:'⇔',xmapsto:'↦'}[k];
        const m=mo(ar,' stretchy="true" minsize="1.8em"');return at(o!=null?`<munderover>${m}${sub(o)}${a}</munderover>`:`<mover>${m}${a}</mover>`,'rel')}
      case 'boxed':return at(`<mrow style="border:1px solid;padding:.15em .3em">${arg()}</mrow>`);
      case 'fbox':return at(`<mrow style="border:1px solid;padding:.15em .3em">${textNode(raw())}</mrow>`);
      case 'cancel':case 'bcancel':case 'xcancel':{const d=k==='cancel'?'to top right':'to bottom right',g=x=>`linear-gradient(${x},transparent calc(50% - .04em),currentColor calc(50% - .04em),currentColor calc(50% + .04em),transparent calc(50% + .04em))`;
        return at(`<mrow style="background:${k==='xcancel'?g('to top right')+','+g('to bottom right'):g(d)}">${arg()}</mrow>`)}
      case 'textcolor':{const col=color(),a=arg();return at(col?`<mstyle mathcolor="${col}">${a}</mstyle>`:a)}
      case 'colorbox':{const col=color(),t=raw();return at(col?`<mstyle mathbackground="${col}">${textNode(t)}</mstyle>`:textNode(t))}
      case 'phantom':return at(`<mphantom>${arg()}</mphantom>`);
      case 'hphantom':return at(`<mpadded height="0" depth="0"><mphantom>${arg()}</mphantom></mpadded>`);
      case 'vphantom':return at(`<mpadded width="0"><mphantom>${arg()}</mphantom></mpadded>`);
      case 'mathstrut':return at('<mpadded width="0"><mphantom><mo stretchy="false">(</mo></mphantom></mpadded>');
      case 'not':{const a=atom();if(!a)bad();const m=/^<mo([^>]*)>(.)<\/mo>$/u.exec(a.h);
        return m?at(mo(TX_NOT[m[2]]||m[2]+'\u0338',m[1]),'rel'):at(`<mrow>${a.h}${mo('\u0338')}</mrow>`,'rel')}
      case 'pmod':{const a=arg();return at(`<mrow><mspace width="1em"></mspace>${mo('(',' stretchy="false"')}<mi>mod</mi><mspace width=".333em"></mspace>${a}${mo(')',' stretchy="false"')}</mrow>`)}
      case 'pod':{const a=arg();return at(`<mrow><mspace width="1em"></mspace>${mo('(',' stretchy="false"')}${a}${mo(')',' stretchy="false"')}</mrow>`)}
      case 'bmod':return at(mo('mod',' lspace="0.2222em" rspace="0.2222em"'),'bin');
      case 'mod':return at(`<mrow><mspace width="1em"></mspace><mi>mod</mi><mspace width=".333em"></mspace></mrow>`);
      case 'tag':{const star=src[i]==='*';if(star)i++;const t=raw();return at(`<mrow><mspace width="2em"></mspace><mtext>${E(star?t:'('+t+')')}</mtext></mrow>`,'sp')}
      case 'label':raw();return null;
      case 'hspace':case 'mspace':{if(src[i]==='*')i++;const m=/^\s*(-?[\d.]+)\s*(em|ex|pt|mu|px|mm|cm|in)?\s*$/.exec(raw());
        if(!m)return null;const v=parseFloat(m[1])*({em:1,ex:.45,pt:.1,mu:1/18,px:.0625,mm:.284,cm:2.84,in:7.2}[m[2]||'em']);return v>0?space(+v.toFixed(3)):null}
      case 'kern':case 'mkern':case 'mskip':case 'hskip':{const m=/^\s*(-?[\d.]+)\s*(em|ex|pt|mu|px|mm|cm|in)/.exec(src.slice(i));if(m){i+=m[0].length;
        const v=parseFloat(m[1])*({em:1,ex:.45,pt:.1,mu:1/18,px:.0625,mm:.284,cm:2.84,in:7.2}[m[2]]);return v>0?space(+v.toFixed(3)):null}return null}
      case 'substack':{expect('{');const rs=rows();expect('}');return at(`<mstyle scriptlevel="1">${table(rs,'substack')}</mstyle>`)}
      case 'begin':return env();
      case 'nonumber':case 'notag':case 'relax':case 'limits':case 'nolimits':case 'allowbreak':case 'nobreak':case 'strut':case 'protect':case 'displaystyle':case 'textstyle':return null;
    }
    return at(`<mtext class="mathunk">${E('\\'+k)}</mtext>`)}

  const rs=rows();ws();if(i<n)bad();
  if(rs.length===1&&rs[0].cells.length===1)return row(rs[0].cells[0].length?rs[0].cells[0]:[at('<mrow></mrow>')]);
  return table(rs,rs.some(r=>r.cells.length>1)?'aligned':'gathered')}

const MATH_CACHE=new Map();
function texToMathML(src,display){const key=(display?'D':'I')+src;if(MATH_CACHE.has(key))return MATH_CACHE.get(key);
  let h=null;if(src.trim()&&src.length<=20000){try{const body=texMath(src);
    h=`<math${display?' display="block"':''}><semantics>${body.startsWith('<mrow>')?body:`<mrow>${body}</mrow>`}<annotation encoding="application/x-tex">${esc(src.trim())}</annotation></semantics></math>`;
    if(display)h=`<span class="mathblock">${h}</span>`}catch(e){h=null}}
  if(MATH_CACHE.size>500)MATH_CACHE.clear();MATH_CACHE.set(key,h);return h}

/* Cut the formulas out of a markdown block: $$..$$ and \[..\] as display math, $..$ and \(..\)
   inline, a bare \begin{align}..\end{align} (and equation, gather, multline) as display math.
   An inline $ follows Pandoc: a non-space right after the opening $, a non-space right before the
   closing one, and no digit right after it, so "$5 and $10" stays text. `Code` and the address
   of a [link](https://...) are left alone, \$ is a dollar. Each formula leaves a mark of two control characters the escaping keeps. */
export function mathCut(text){if(!/[$\\]/.test(text))return {s:text,list:[]};
  text=text.replace(/[\u0002\u0003]/g,'');let out='',i=0;const list=[],n=text.length;
  const put=(src,disp,rawText)=>{const h=texToMathML(src,disp);if(h==null){out+=rawText;return}list.push(h);out+='\u0002'+(list.length-1)+'\u0003'};
  while(i<n){const c=text[i];
    if(c==='`'){const j=text.indexOf('`',i+1);if(j<0){out+=text.slice(i);break}out+=text.slice(i,j+1);i=j+1;continue}
    if(c===']'&&text[i+1]==='('){const m=/^\]\(https?:\/\/[^)\s]+\)/.exec(text.slice(i,i+2100));if(m){out+=m[0];i+=m[0].length;continue}}
    if(c==='\\'){const d=text[i+1];
      if(d==='$'){out+='$';i+=2;continue}
      if(d==='('||d==='['){const close=d==='('?'\\)':'\\]',j=text.indexOf(close,i+2);
        if(j>=0&&(d==='['||!text.slice(i+2,j).includes('\n\n'))){put(text.slice(i+2,j),d==='[',text.slice(i,j+2));i=j+2;continue}}
      if(d==='b'){const m=/^\\begin\{(equation|align|gather|multline|eqnarray|alignat)(\*?)\}/.exec(text.slice(i,i+30));
        if(m){const end=`\\end{${m[1]}${m[2]}}`,j=text.indexOf(end,i);if(j>=0){const s=text.slice(i,j+end.length);put(s,true,s);i=j+end.length;continue}}}
      out+=c+(d||'');i+=d?2:1;continue}
    if(c==='$'){
      if(text[i+1]==='$'){const j=text.indexOf('$$',i+2);if(j>i+2){put(text.slice(i+2,j),true,text.slice(i,j+2));i=j+2;continue}out+='$$';i+=2;continue}
      const nx=text[i+1];
      if(nx&&!/\s/.test(nx)){let j=i+1;const par=text.indexOf('\n\n',i),tick=text.indexOf('`',i),end=Math.min(par<0?n:par,tick<0?n:tick);
        while((j=text.indexOf('$',j))>0&&text[j-1]==='\\')j++;
        if(j>i+1&&j<end&&!/\s/.test(text[j-1])&&!/[0-9]/.test(text[j+1]||'')){put(text.slice(i+1,j),false,text.slice(i,j+1));i=j+1;continue}}
      out+=c;i++;continue}
    out+=c;i++}
  return {s:out,list}}
export const mathPut=(html,list)=>list.length?html.replace(/\u0002(\d+)\u0003/g,(m,k)=>list[+k]||''):html;
