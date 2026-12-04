// Structural data adapters and independent witness replay. No downloaded text
// participates in instructions, code, SQL construction, or resource acquisition.
const UINT=x=>Number.isInteger(x)&&x>=0&&x<=0xffffffff;
export function validateCorpus(d) {
  if(d?.schema!=='sbom-corpus.v1'||!Array.isArray(d.components)||!Array.isArray(d.edges)||!Array.isArray(d.snapshots)||!Array.isArray(d.findings)||d.components.length>1_000_000||d.edges.length>2_000_000||d.findings.length>1_000_000||d.snapshots.length>1000)throw Error('Unsupported or oversized corpus');
  d.snapshots.forEach((s,i)=>{if(s.id!==i||!UINT(s.root)||s.root>=d.components.length||!/^[-A-Za-z0-9_.]+\/[-A-Za-z0-9_.]+$/.test(s.repository)||!/^v?\d+\.\d+\.\d+$/.test(s.release)||!(/^[a-f0-9]{40}$/.test(s.commit))||!(/^[a-f0-9]{64}$/.test(s.sha256)))throw Error('Invalid source provenance');});
  d.components.forEach((c,i)=>{if(c.id!==i||!UINT(c.snapshot)||c.snapshot>=d.snapshots.length||typeof c.name!=='string'||c.name.length>214||! /^(?:@[A-Za-z0-9_.~-]+\/)?[A-Za-z0-9_.~-]+$/.test(c.name)||typeof c.version!=='string'||c.version.length>128||!(c.purl===null||typeof c.purl==='string'&&c.purl.length<512))throw Error('Invalid package version entry');});
  for(const e of d.edges)if(!UINT(e.dependent)||!UINT(e.dependency)||e.dependent>=d.components.length||e.dependency>=d.components.length||d.components[e.dependent].snapshot!==e.snapshot||d.components[e.dependency].snapshot!==e.snapshot)throw Error('Invalid dependency edge');
  for(const f of d.findings)if(!UINT(f.component)||f.component>=d.components.length||f.snapshot!==d.components[f.component].snapshot||typeof f.advisory!=='string'||f.advisory.length>96||!/^GHSA-[a-z0-9-]+$|^[A-Z][A-Z0-9_-]+-\d[0-9A-Za-z_.-]*$/.test(f.advisory))throw Error('Invalid advisory identity');
  return d;
}
const atom=(relation,...names)=>({relation,terms:names.map(variable=>({variable}))});
export function source(total,edges,vulnerable) {
  return {domain:total,max_rows:total,relations:[{name:'depends',arity:2,input:true},{name:'vulnerable',arity:1,input:true},{name:'affected',arity:1,input:false}],rules:[{head:atom('affected','P'),body:[atom('vulnerable','P')]},{head:atom('affected','P'),body:[atom('depends','P','Q'),atom('affected','Q')]}],facts:[edges,vulnerable,new Uint32Array(0)]};
}
export function reach(total,edges,seeds) {
  const parents=Array.from({length:total},()=>[]);
  for(let i=0;i<edges.length;i+=2)parents[edges[i+1]].push(edges[i]);
  const found=new Uint8Array(total),queue=new Uint32Array(total);let head=0,tail=0;
  for(const node of seeds)if(!found[node]){found[node]=1;queue[tail++]=node;}
  while(head<tail)for(const node of parents[queue[head++]])if(!found[node]){found[node]=1;queue[tail++]=node;}
  return found;
}
export function exposureDistances(total,edges,seeds) {
  const offsets=new Uint32Array(total+1);
  for(let i=1;i<edges.length;i+=2)offsets[edges[i]+1]++;
  for(let i=1;i<=total;i++)offsets[i]+=offsets[i-1];
  const cursor=offsets.slice(),parents=new Uint32Array(edges.length/2);
  for(let i=0;i<edges.length;i+=2)parents[cursor[edges[i+1]]++]=edges[i];
  const distance=new Int32Array(total).fill(-1),queue=new Uint32Array(total);let head=0,tail=0;
  for(const node of seeds)if(distance[node]<0){distance[node]=0;queue[tail++]=node;}
  while(head<tail){const child=queue[head++];for(let i=offsets[child];i<offsets[child+1];i++){const node=parents[i];if(distance[node]<0){distance[node]=distance[child]+1;queue[tail++]=node;}}}
  return distance;
}
export function shortestExposurePath(edges,distance,start) {
  if(!Number.isInteger(start)||start<0||start>=distance.length||distance[start]<0)throw Error('No matched exposure path');
  const offsets=new Uint32Array(distance.length+1);
  for(let i=0;i<edges.length;i+=2)offsets[edges[i]+1]++;
  for(let i=1;i<offsets.length;i++)offsets[i]+=offsets[i-1];
  const cursor=offsets.slice(),children=new Uint32Array(edges.length/2);
  for(let i=0;i<edges.length;i+=2)children[cursor[edges[i]]++]=edges[i+1];
  const path=new Array(distance[start]+1);path[0]=start;let node=start,length=1;
  while(distance[node]>0){let next=-1;for(let i=offsets[node];i<offsets[node+1];i++)if(distance[children[i]]===distance[node]-1){next=children[i];break;}if(next<0)throw Error('Shortest path disagrees with dependency graph');path[length++]=next;node=next;}
  return path;
}
export function checkExposure(total,edges,seeds,certificate) {
  const expected=reach(total,edges,seeds),actual=new Uint8Array(total);
  // Both admitted rules have unary affected heads: one tuple per derivation.
  if(certificate.rules.length!==certificate.tuples.length)throw Error('Certificate tuple shape');
  for(const id of certificate.tuples){if(id>=total||actual[id])throw Error('Invalid derived package version');actual[id]=1;}
  for(let i=0;i<total;i++)if(expected[i]!==actual[i])throw Error('Exposure disagrees with independent graph traversal');
  return actual;
}
const version=tag=>tag.replace(/^v/,'').split('.').map(Number);
const newer=(a,b)=>{a=version(a);b=version(b);for(let i=0;i<3;i++)if(a[i]!==b[i])return a[i]>b[i];return false;};
export function portfolio(data,advisory,{maximumFamilies=128,maxima=[512,256],baselines=null,noNewAdvisories=false}={}) {
  const unknown=data.snapshots.map(()=>0);for(const c of data.components)if(!c.purl)unknown[c.snapshot]++;
  const findings=data.snapshots.map(()=>new Set()),packages=data.snapshots.map(()=>new Set()),groups=new Map();
  for(const f of data.findings)findings[f.snapshot].add(f.advisory);
  for(const c of data.components)if(c.purl)packages[c.snapshot].add(c.purl);
  for(const s of data.snapshots){const list=groups.get(s.repository)??[];list.push(s);groups.set(s.repository,list);}
  const jobs=[],blocked=[],blockedDetails=[],selected=baselines===null?null:new Set(baselines);
  if(selected){if(selected.size>maximumFamilies)throw Error('Selected project limit exceeded');const repos=new Set();for(const id of selected){const snapshot=data.snapshots[id];if(!Number.isInteger(id)||!snapshot||repos.has(snapshot.repository))throw Error('Choose one starting version per root project');repos.add(snapshot.repository);}maxima=[512,selected.size];}
  for(const base of data.snapshots) {
    if(selected&&!selected.has(base.id))continue;
    if(!findings[base.id].has(advisory))continue;
    const options=[];let clean=0,admitted=0;
    for(const target of groups.get(base.repository)) {
      if(!newer(target.release,base.release)||findings[target.id].has(advisory))continue;
      clean++;let changes=0;for(const p of packages[base.id])if(!packages[target.id].has(p))changes++;
      for(const p of packages[target.id])if(!packages[base.id].has(p))changes++;
      // Dependency changes are rounded to groups of 50; project policies
      // count whether an upgrade crosses a major version, rather than effort.
      const major=version(target.release)[0]>version(base.release)[0],newAdvisories=[...findings[target.id]].filter(a=>!findings[base.id].has(a)).length;
      if(noNewAdvisories&&newAdvisories)continue;admitted++;
      const loads=[Math.max(1,Math.ceil(changes/50)),selected?Number(major):1+Math.max(0,version(target.release)[0]-version(base.release)[0])];
      if(loads.every((v,i)=>v<=maxima[i]))options.push({target:target.id,unknown_components:unknown[target.id],loads,component_changes:changes,new_advisories:[...findings[target.id]].filter(a=>!findings[base.id].has(a)).length,total_advisories:findings[target.id].size});
    }
    if(options.length)jobs.push({baseline:base.id,options});else if(selected){blocked.push(base.id);blockedDetails.push({baseline:base.id,reason:!clean?'no-recorded-clean-later-version':!admitted?'additional-advisory-policy':'outside-change-range'});}
  }
  const bounded=jobs.slice(0,maximumFamilies);
  if(selected)maxima=[maxima[0],bounded.length];
  return {advisory,mode:selected?'project-policy':'historical-versions',baselines:baselines?.slice()??null,noNewAdvisories,blocked,blockedDetails,selected_projects:selected?.size??null,jobs:bounded,eligible:jobs.length,maxima,input:{dimensions:2,maxima,families:bounded.map(j=>j.options.map(o=>o.loads))},limits:'Historical dependency exposure for the selected advisory. Replacement graphs are not compatibility tests; other advisories can remain or be introduced.'};
}
export function greedy(jobs,capacity) {
  const candidates=jobs.flatMap((job,i)=>job.options.map((o,j)=>({i,j,loads:o.loads,score:o.loads[0]/Math.max(1,capacity[0])+o.loads[1]/Math.max(1,capacity[1])}))).sort((a,b)=>a.score-b.score||a.i-b.i||a.j-b.j);
  const choices=new Array(jobs.length).fill(0xffffffff),used=[0,0];let scheduled=0;
  for(const c of candidates)if(choices[c.i]===0xffffffff&&c.loads.every((v,r)=>v+used[r]<=capacity[r])){choices[c.i]=c.j;scheduled++;used[0]+=c.loads[0];used[1]+=c.loads[1];}
  return {choices,scheduled,used};
}
export function replayPortfolio(data,plan,answer,capacity) {
  if(answer.choices.length!==plan.jobs.length)throw Error('Remediation witness shape');
  const used=[0,0],selected=[];let count=0;
  const advisorySnapshots=new Set(data.findings.filter(f=>f.advisory===plan.advisory).map(f=>f.snapshot));
  for(let i=0;i<answer.choices.length;i++) {
    const choice=answer.choices[i];if(choice===0xffffffff)continue;
    const job=plan.jobs[i],option=job.options[choice];if(!option)throw Error('Invalid replacement option');
    const before=data.snapshots[job.baseline],after=data.snapshots[option.target];
    if(before.repository!==after.repository||!newer(after.release,before.release)||!advisorySnapshots.has(before.id)||advisorySnapshots.has(after.id))throw Error('Replacement does not remove the selected advisory');
    let changes=0;const a=new Set(data.components.filter(c=>c.snapshot===before.id&&c.purl).map(c=>c.purl)),b=new Set(data.components.filter(c=>c.snapshot===after.id&&c.purl).map(c=>c.purl));
    for(const p of a)if(!b.has(p))changes++;for(const p of b)if(!a.has(p))changes++;
    const major=version(after.release)[0]>version(before.release)[0];
    const loads=[Math.max(1,Math.ceil(changes/50)),plan.mode==='project-policy'?Number(major):1+Math.max(0,version(after.release)[0]-version(before.release)[0])];
    if(plan.baselines&&!plan.baselines.includes(before.id))throw Error('Upgrade leaves selected starting versions');
    if(plan.noNewAdvisories){const oldSet=new Set(data.findings.filter(f=>f.snapshot===before.id).map(f=>f.advisory));if(data.findings.some(f=>f.snapshot===after.id&&!oldSet.has(f.advisory)))throw Error('Upgrade introduces a recorded advisory');}
    if(changes!==option.component_changes||loads.some((v,r)=>v!==option.loads[r]))throw Error('Replacement costs disagree with source graph');
    used[0]+=loads[0];used[1]+=loads[1];count++;selected.push({before:before.id,after:after.id,changes,new_advisories:option.new_advisories,unknown_components:option.unknown_components});
  }
  if(count!==answer.scheduled||used.some((v,r)=>v>capacity[r]))throw Error('Remediation budget exceeded');
  return {count,used,selected};
}
