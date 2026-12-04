import {createDuckDBWorker} from '/ergodis/sbom-workbench-assets/duckdb-worker.js';
import * as duckdb from '/ergodis/sbom-vendor/duckdb.js';
import {validateCorpus,portfolio,checkExposure,exposureDistances,shortestExposurePath,replayPortfolio} from './model.js';
let db,connection,data,plan,lastAnalysis;
const plain=table=>table.toArray().map(row=>JSON.parse(JSON.stringify(row.toJSON(),(_,v)=>typeof v==='bigint'?v.toString():v)));
const query=async sql=>plain(await connection.query(sql));
async function readBounded(stream,maximum) {
  const reader=stream.getReader(),parts=[];let size=0;
  while(true){const {done,value}=await reader.read();if(done)break;size+=value.length;if(size>maximum){await reader.cancel();throw Error('Corpus byte limit');}parts.push(value);}
  return new Uint8Array(await new Blob(parts).arrayBuffer());
}
async function schema() {
  const columns=await query("SELECT table_name,column_name,data_type FROM information_schema.columns WHERE table_schema='main' ORDER BY table_name,ordinal_position");
  const tables=[];for(const name of ['snapshots','components','edges','findings','advisories','affected']){const fields=columns.filter(c=>c.table_name===name);if(fields.length)tables.push({name,rows:Number((await query('SELECT count(*) AS n FROM '+name))[0].n),columns:fields.map(c=>({name:c.column_name,type:c.data_type}))});}return tables;
}
async function labels(corpusHash) {
  const response=await fetch('/ergodis/sbom-workbench-assets/advisory-labels.json');if(!response.ok)throw Error('Advisory descriptions are unavailable');
  const bytes=await readBounded(response.body,4<<20),expected=(await(await fetch('/ergodis/sbom-workbench-assets/advisory-labels.sha256')).text()).trim(),actual=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',bytes)),v=>v.toString(16).padStart(2,'0')).join('');
  if(actual!==expected)throw Error('Advisory description integrity mismatch');
  let result;try{result=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(bytes));}catch{throw Error('Invalid advisory descriptions');}
  if(result.schema!=='sbom-advisory-labels.v1'||result.corpus_sha256!==corpusHash||result.source!=='https://api.osv.dev/v1/vulns/'||!Array.isArray(result.advisories)||result.advisories.length>5000)throw Error('Advisory description shape');
  const admitted=new Set(data.findings.map(f=>f.advisory)),seen=new Set();
  for(const r of result.advisories){if(!admitted.has(r.id)||seen.has(r.id)||typeof r.title!=='string'||r.title.length>300||(r.title&&!/^[A-Za-z0-9 .,;:'"()/_+@&!?%<>=\-]+$/.test(r.title))||/<[^>]*>/.test(r.title)||typeof r.response_sha256!=='string'||(r.response_sha256&&!/^[a-f0-9]{64}$/.test(r.response_sha256)))throw Error('Invalid advisory display fields');seen.add(r.id);}
  if(seen.size!==admitted.size)throw Error('Missing advisory display identities');
  if(typeof result.collected_at!=='string'||!/^\d{4}-\d{2}-\d{2}T[0-9:.+Z-]+$/.test(result.collected_at))throw Error('Invalid advisory collection timestamp');
  return {rows:result.advisories.map(r=>({id:r.id,title:r.title,response_sha256:r.response_sha256})),hash:actual,collected_at:result.collected_at};
}
async function load() {
  const started=performance.now();
  const response=await fetch('/ergodis/sbom-workbench-assets/corpus.json.gz');if(!response.ok)throw Error('Corpus is unavailable');
  const compressed=await readBounded(response.body,32<<20);
  const expected=(await (await fetch('/ergodis/sbom-workbench-assets/corpus.sha256')).text()).trim();
  const actual=Array.from(new Uint8Array(await crypto.subtle.digest('SHA-256',compressed)),v=>v.toString(16).padStart(2,'0')).join('');
  if(actual!==expected)throw Error('Corpus integrity mismatch');
  const decoded=await readBounded(new Blob([compressed]).stream().pipeThrough(new DecompressionStream('gzip')),128<<20);
  let parsed;try{parsed=JSON.parse(new TextDecoder('utf-8',{fatal:true}).decode(decoded));}catch{throw Error('Invalid corpus JSON');}
  data=validateCorpus(parsed);
  const worker=createDuckDBWorker();
  db=new duckdb.AsyncDuckDB(new duckdb.ConsoleLogger(duckdb.LogLevel.ERROR),worker);
  await db.instantiate('/ergodis/sbom-vendor/duckdb-eh.wasm');connection=await db.connect();
  await connection.query("SET autoload_known_extensions=false; SET autoinstall_known_extensions=false;");
  const fields={snapshots:['id','repository','release','commit','sha256','root','components','edges'],components:['id','snapshot','name','version','purl'],edges:['dependent','dependency','snapshot'],findings:['component','advisory','snapshot']};
  for(const name of ['snapshots','components','edges','findings']) {
    const rows=data[name].map(row=>Object.fromEntries(fields[name].map(key=>[key,row[key]])));
    if(rows.length)await connection.insertArrowTable(duckdb.tableFromJSON(rows),{name,create:true});
    else if(name==='findings')await connection.query('CREATE TABLE findings(component UINTEGER, advisory VARCHAR, snapshot UINTEGER)');
    else throw Error('Empty corpus table');
  }
  const descriptions=await labels(actual);await connection.insertArrowTable(duckdb.tableFromJSON(descriptions.rows),{name:'advisories',create:true});
  const coverage=(await query(`WITH dependencies AS (
    SELECT c.*,s.repository FROM components c JOIN snapshots s ON c.snapshot=s.id WHERE c.id<>s.root
  ), roots AS (
    SELECT c.name,c.purl,s.repository FROM snapshots s JOIN components c ON c.id=s.root
  ) SELECT
    (SELECT count(*) FROM dependencies) AS dependency_entries,
    (SELECT count(DISTINCT name) FROM dependencies) AS dependencies,
    (SELECT count(*) FROM (SELECT DISTINCT name,version FROM dependencies)) AS dependency_versions,
    (SELECT count(DISTINCT r.repository) FROM roots r WHERE EXISTS (SELECT 1 FROM dependencies d WHERE d.repository<>r.repository AND d.name=r.name)) AS projects_used_as_dependencies,
    (SELECT count(DISTINCT r.repository) FROM roots r WHERE r.purl IS NOT NULL AND EXISTS (SELECT 1 FROM dependencies d WHERE d.repository<>r.repository AND d.purl=r.purl)) AS projects_used_at_exact_version`))[0];
  for(const key of Object.keys(coverage))coverage[key]=Number(coverage[key]);
  return {coverage,snapshots:data.snapshots,matching:data.matching,corpus_sha256:actual,totals:{snapshots:data.snapshots.length,repositories:new Set(data.snapshots.map(s=>s.repository)).size,components:data.components.length,edges:data.edges.length,findings:data.findings.length,excluded:data.exclusions.length},load_ms:performance.now()-started,schema:await schema(),description_sha256:descriptions.hash,description_collected_at:descriptions.collected_at,advisories:await query("SELECT f.advisory,a.title,count(*) AS findings,count(DISTINCT f.snapshot) AS snapshots,count(DISTINCT s.repository) AS repositories,min(c.name) AS package,count(DISTINCT c.name) AS packages FROM findings f JOIN advisories a ON a.id=f.advisory JOIN components c ON c.id=f.component JOIN snapshots s ON s.id=f.snapshot GROUP BY f.advisory,a.title ORDER BY snapshots DESC,findings DESC")};
}
self.onmessage=async({data:message})=>{
  try {
    let result,transfer=[];
    if(message.op==='load')result=await load();
    else {
      if(!connection)throw Error('Load a corpus first');
      if(message.op==='schema')result=await schema();
      else if(message.op==='source') {
        const started=performance.now(),advisory=message.advisory;
        const statement=await connection.prepare('SELECT DISTINCT component FROM findings WHERE (? IS NULL OR advisory=?) ORDER BY component');
        const vulnerable=Uint32Array.from(plain(await statement.query(advisory,advisory)).map(r=>Number(r.component)));await statement.close();
        // Canonical fact ordering is a contract of the prepared Ergodis source.
        const edgeRows=await query('SELECT dependent,dependency FROM edges ORDER BY dependent,dependency');
        const edges=new Uint32Array(edgeRows.length*2);edgeRows.forEach((e,i)=>{edges[i*2]=Number(e.dependent);edges[i*2+1]=Number(e.dependency);});
        result={total:data.components.length,edges,vulnerable,query_ms:performance.now()-started};transfer=[edges.buffer,vulnerable.buffer];
      } else if(message.op==='check') {
        const vulnerable=Uint32Array.from([...new Set(data.findings.filter(f=>message.advisory===null||f.advisory===message.advisory).map(f=>f.component))].sort((a,b)=>a-b));
        const edges=new Uint32Array(data.edges.length*2);data.edges.forEach((e,i)=>{edges[2*i]=e.dependent;edges[2*i+1]=e.dependency;});
        const checked=checkExposure(data.components.length,edges,vulnerable,message.certificate);
        lastAnalysis={advisory:message.advisory,certificate:message.certificate,edges,vulnerable};
        const records=data.components.filter(c=>checked[c.id]).map(c=>({component:c.id,snapshot:c.snapshot}));
        await connection.query('DROP TABLE IF EXISTS affected');
        if(records.length)await connection.insertArrowTable(duckdb.tableFromJSON(records),{name:'affected',create:true});
        else await connection.query('CREATE TABLE affected(component UINTEGER,snapshot UINTEGER)');
        const distance=exposureDistances(data.components.length,edges,vulnerable),histogram=[],direct=new Uint32Array(data.snapshots.length);
        lastAnalysis.distance=distance;
        for(const node of vulnerable)direct[data.components[node].snapshot]++;
        for(let node=0;node<distance.length;node++){if((distance[node]>=0)!==!!checked[node])throw Error('Distance traversal disagrees with checked exposure');if(distance[node]>=0)histogram[distance[node]]=(histogram[distance[node]]||0)+1;}
        const inventory=(await query('SELECT s.id,s.root,s.repository,s.release,s.components,count(a.component) AS affected_components FROM snapshots s LEFT JOIN affected a ON a.snapshot=s.id GROUP BY s.id,s.root,s.repository,s.release,s.components ORDER BY s.repository,s.release,s.id')).map(r=>({...r,id:Number(r.id),root:Number(r.root),components:Number(r.components),affected_components:Number(r.affected_components),direct_matches:direct[Number(r.id)],affected:!!checked[Number(r.root)],shortest_distance:distance[Number(r.root)]}));
        result={components:records.length,roots:inventory.filter(r=>r.affected).length,rows:inventory.filter(r=>r.affected),inventory,histogram:Array.from({length:histogram.length},(_,links)=>({links,count:histogram[links]||0}))};
      } else if(message.op==='chain') {
        if(!lastAnalysis||lastAnalysis.advisory!==message.advisory||!Number.isInteger(message.root)||!data.snapshots.some(s=>s.root===message.root))throw Error('No matching checked analysis');
        if(message.shortest){const {certificate,edges,vulnerable,distance}=lastAnalysis,nodes=shortestExposurePath(edges,distance,message.root),claimed=new Set(certificate.tuples);if(nodes.some(n=>!claimed.has(n))||!vulnerable.includes(nodes.at(-1)))throw Error('Shortest explanation leaves the checked affected set');result={chain:nodes.map(n=>({component:data.components[n].name,version:data.components[n].version})),advisory:message.advisory,shortest:true};}
        else {
        const {certificate,edges,vulnerable}=lastAnalysis,index=new Int32Array(data.components.length).fill(-1),chain=[];
        certificate.tuples.forEach((node,i)=>{index[node]=i;});
        let node=message.root;const seen=new Set(),facts=edges.length/2+vulnerable.length;
        while(true) {
          if(seen.has(node)||chain.length>1000)throw Error('Invalid certificate path');seen.add(node);
          const i=index[node];if(i<0)throw Error('Missing derivation');
          const c=data.components[node];chain.push({component:c.name,version:c.version});
          if(certificate.rules[i]===0){if(!vulnerable.includes(node))throw Error('Path ends outside matched package versions');break;}
          if(certificate.rules[i]!==1)throw Error('Invalid dependency derivation');
          const edge=certificate.premises[2*i]-1,prior=certificate.premises[2*i+1]-facts-1;
          if(edge<0||edge>=edges.length/2||prior<0||prior>=i||edges[2*edge]!==node||edges[2*edge+1]!==certificate.tuples[prior])throw Error('Path premise mismatch');
          node=edges[2*edge+1];
        }
        result={chain,advisory:message.advisory};
        }
      } else if(message.op==='portfolio') {
        plan=portfolio(data,message.advisory,{baselines:message.baselines??null,noNewAdvisories:message.noNewAdvisories===true});result={...plan};
      } else if(message.op==='best-portfolio') {
        const candidates=await query('SELECT advisory,count(DISTINCT snapshot) AS n FROM findings GROUP BY advisory HAVING n>=40 ORDER BY n DESC LIMIT 100');
        let best=null;for(const candidate of candidates){const next=portfolio(data,candidate.advisory);if(!best||next.jobs.length>best.jobs.length)best=next;}
        if(!best?.jobs.length)throw Error('No source-backed replacement portfolio');plan=best;result=best;
      } else if(message.op==='replay') {
        if(!plan)throw Error('No remediation source');result=replayPortfolio(data,plan,message.answer,message.capacity);
      } else if(message.op==='report') {
        const reports={precision:'SELECT 18446744073709551615::UBIGINT AS exact_value',inventory:'SELECT s.repository,s.release,count(*) AS components FROM components c JOIN snapshots s ON c.snapshot=s.id GROUP BY s.repository,s.release ORDER BY components DESC LIMIT 100',findings:'SELECT c.name,c.version,count(DISTINCT f.advisory) AS advisories,count(DISTINCT c.snapshot) AS releases FROM findings f JOIN components c ON c.id=f.component GROUP BY c.name,c.version ORDER BY releases DESC,advisories DESC LIMIT 100',shared:'SELECT c.name,count(DISTINCT snapshot) AS releases FROM components c GROUP BY c.name ORDER BY releases DESC LIMIT 100'};
        if(!Object.hasOwn(reports,message.report))throw Error('Unknown report');result={sql:reports[message.report],rows:await query(reports[message.report])};
      } else throw Error('Unknown operation');
    }
    self.postMessage({id:message.id,result},transfer);
  }catch(error){self.postMessage({id:message.id,error:String(error.message??error)});}
};
