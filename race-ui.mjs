import {formatElapsedTime} from './evolve-progress.mjs';
/** Shared presentation and ownership primitives; domain outcomes stay in adapters. */
export function raceResultRow(document, arm, learnedLabel = null) {
  const row = document.createElement('div');
  row.className = 'race-result';
  row.dataset.arm = arm;
  const label = document.createElement('span');
  label.className = 'race-key ' + (arm === 'baseline' ? 'control' : arm === 'specialized' ? 'specialized' : 'evolved');
  label.textContent = arm === 'baseline' ? 'Search without Evolve' : arm === 'specialized' ? learnedLabel || 'Specialized Solver' : learnedLabel || 'Evolve';
  const result = document.createElement('strong');
  const detail = document.createElement('span');
  detail.className = 'muted';
  row.append(label, result, detail);
  return {row, result, detail};
}

/** Retired generations can never publish, including after asynchronous cleanup. */
export function createRaceViewScope() {
  let generation = 0;
  return {
    get current() { return generation; },
    next() { return ++generation; },
    accepts(token) { return token === generation; },
    publish(token, action) {
      if (token !== generation) return false;
      action();
      return true;
    },
  };
}

/** One visibility boundary for a selected workload and its result panels. */
export function createRacePanels(elements) {
  return {
    reset(message = '') {
      elements.results.hidden = true;
      elements.history.hidden = true;
      elements.history.open = false;
      elements.placeholder.hidden = false;
      elements.placeholder.textContent = message;
    },
    showResults(kind = 'grid') {
      const grid = kind === 'grid';
      elements.results.hidden = !grid;
      elements.history.hidden = !grid;
      elements.placeholder.hidden = grid;
    },
    pending(message) {
      if (elements.results.hidden && !elements.placeholder.querySelector('.race-result')) elements.placeholder.textContent = message;
    },
  };
}

/** One sentence on who finished first: this run's arms against the published configurations. */
export function publishedVerdict(completed,timeouts,arms){
 const best=completed[0],done=arms.filter(a=>a.complete).sort((a,b)=>a.seconds-b.seconds),ours=done[0];
 const limit=timeouts.length?Math.max(...timeouts.map(r=>r.seconds)):null;
 if(!best)return `No published configuration finished${limit?` within ${Math.round(limit).toLocaleString("en-US")} s`:''}${ours?`; in this run, Ergodis ${ours.label} finished in ${formatElapsedTime(ours.seconds)}`:arms.length?'; this run did not finish either':''}.`;
 if(!ours)return `Fastest published configuration: ${best.solver} · ${best.strategy}, ${formatElapsedTime(best.seconds)}${arms.length?'; this run did not finish':''}.`;
 const ahead=completed.filter(r=>r.seconds<ours.seconds).length;
 return ahead?`${ahead} published configuration${ahead>1?'s':''} finished before this run; the fastest, ${best.solver} · ${best.strategy}, took ${formatElapsedTime(best.seconds)} against ${formatElapsedTime(ours.seconds)} for Ergodis ${ours.label}.`:`This run finished first: Ergodis ${ours.label} took ${formatElapsedTime(ours.seconds)}; the fastest published configuration, ${best.solver} · ${best.strategy}, took ${formatElapsedTime(best.seconds)}.`;
}

/**
 * What this run returns beyond the published distance: the logical error
 * itself, which the page's certificate check replays against the source, and
 * the symmetries the Evolve arm checked inside its timed race.
 */
export function publishedProof(arms){
 const witnessed=arms.filter(a=>a.witness),checked=arms.find(a=>a.symmetries>0);if(!witnessed.length)return '';
 return `The published tables report the distance alone. Ergodis also returns the smallest logical error it found, and Verify certificates replays it against the original parity checks outside the timed race.${checked?` The time for Ergodis ${checked.label} includes checking each of the ${checked.symmetries} coordinate symmetr${checked.symmetries===1?'y':'ies'} it used.`:''}`;
}

/**
 * Optional source comparison shared by live and recorded race result views.
 * `raw.arms` lists this run's finished or stopped arms as
 * `{label, seconds, complete, result}`; they are ranked with the three
 * fastest published configurations, and the first row is marked.
 */
export function renderPublishedBenchmark(container,raw){
 container.replaceChildren();container.hidden=!raw?.benchmark;if(container.hidden)return;container.style.cssText='margin:16px 0 0;padding-top:12px;border-top:1px solid var(--eg-border);font-size:var(--eg-fs-small,13.5px);overflow-wrap:anywhere';
 const b=raw.benchmark,arms=raw.arms??[],section=document.createElement('section');
 const ok=r=>r.status.includes('{OK}'),completed=b.published.results.filter(ok).sort((x,y)=>x.seconds-y.seconds),timeouts=b.published.results.filter(r=>!ok(r));
 const verdict=document.createElement('p');verdict.className='published-verdict';verdict.style.cssText='margin:0 0 8px;font-weight:600;color:var(--eg-text);font-size:var(--eg-fs-body,15px)';verdict.textContent=publishedVerdict(completed,timeouts,arms)+(arms.some(a=>a.witness)?' Ergodis also returns the logical error itself.':'');const proofText=publishedProof(arms);const proof=document.createElement('p');proof.className='published-proof';proof.hidden=!proofText;proof.style.cssText='margin:0 0 10px;padding:6px 10px;border-left:3px solid var(--eg-accent);background:var(--eg-surface-2);color:var(--eg-text-2);font-size:var(--eg-fs-small,13.5px)';proof.textContent=proofText?'✓ '+proofText:'';
 const rows=[...completed.slice(0,3).map(r=>({who:r.solver+' · '+r.strategy,source:'Published',seconds:r.seconds,result:r.result,done:true})),...arms.map(a=>({who:'Ergodis · '+a.label+(a.witness?' ✓':''),source:(raw.recorded?'Recorded run':'This run, in your browser')+(a.witness?' · returns the logical error':''),seconds:a.seconds,result:a.result,done:a.complete,ours:true}))].sort((x,y)=>(y.done-x.done)||x.seconds-y.seconds);
 const table=document.createElement('table');table.innerHTML='<thead><tr><th>Solver</th><th style="overflow-wrap:normal">Time</th><th style="overflow-wrap:normal">Result</th></tr></thead>';const body=document.createElement('tbody');
 rows.forEach((r,i)=>{const tr=document.createElement('tr');tr.dataset.source=r.ours?'run':'published';const first=i===0&&r.done;if(first)tr.dataset.first='';for(const [j,value] of [r.who,r.done?formatElapsedTime(r.seconds):'Unfinished · '+formatElapsedTime(r.seconds),r.result].entries()){const td=document.createElement('td');td.textContent=value;td.style.overflowWrap='break-word';if(j===0&&first){const tag=document.createElement('span');tag.textContent='first';tag.style.cssText='margin-left:6px;padding:0 5px;border:1px solid var(--eg-border-2);border-radius:3px;font-size:var(--eg-fs-label,11px);font-weight:600;color:var(--eg-text-2)';td.append(tag);}if(first)td.style.fontWeight='600';if(j===0){const source=document.createElement('small');source.className='muted';source.style.cssText='display:block;font-weight:400;font-size:var(--eg-fs-meta,12.5px)';source.textContent=r.source;td.append(source);}if(j===0&&r.ours)td.style.boxShadow='inset 3px 0 0 var(--eg-d1)';if(j===0)td.style.paddingLeft='8px';tr.append(td);}body.append(tr);});
 if(!completed.length){const tr=document.createElement('tr'),td=document.createElement('td');td.colSpan=3;td.className='muted';td.textContent=`No published configuration completed; ${timeouts.length} timed out, and their results are bounds, not proved distances.`;tr.append(td);body.append(tr);}
 table.style.cssText='width:100%';table.append(body);
 const scroll=document.createElement('div');scroll.style.cssText='overflow-x:auto;max-width:100%';scroll.append(table);
 const p=document.createElement('p');p.textContent=`${b.name} · this run searches ${b.selected_direction} through radius ${raw.radius}${arms.length?'; its times include problem setup':''}. ${b.published.scope}`;p.className='muted';
 const links=document.createElement('p');for(const [label,url] of [['Published results ↗',b.published.url],['Source attribution',b.notice_url],['Data license',b.license_url]]){const a=document.createElement('a');a.textContent=label;a.href=url;a.target='_blank';a.rel='noopener';links.append(a,document.createTextNode(' · '));}
 section.append(verdict,proof,scroll,p,links);container.append(section);
}
