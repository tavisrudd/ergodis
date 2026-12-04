// Synthetic binary-coded storage. Each rack holds one coded unit in each independent stripe.
export const STRIPES=64;
export const COLUMNS=[[1,0],[0,1],[1,1],[1,1]];
export const RACKS=['A','B','C','D'];
export const SERVICES=[{id:4,name:'Object storage'},{id:5,name:'Metadata quorum'},{id:6,name:'Identity service'},{id:7,name:'Front-end API'},{id:8,name:'Application'}];
export const DEPENDS=[[4,5],[6,5],[7,4],[7,6],[8,7]];
export const PLAYER=9,BOT=10;
export const popcount=value=>value.toString(2).replaceAll('0','').length;
export function sourceFor(mask) {
  const available=COLUMNS.map((_,rack)=>rack).filter(rack=>!(mask&(1<<rack)));
  const source={schema:'labelled-composition.v1',field:{kind:'prime',order:2},inner:{rows:1,cols:1,entries:available.length?[{label:[0],cost:0},{label:[1],cost:1}]:[{label:[0],cost:0}]},outer_blocks:(available.length?available:[-1]).map(rack=>({rows:2,cols:1,data:rack<0?[0,0]:COLUMNS[rack]}))};
  return {source,available};
}
export function replay(mask,rack,labels,available) {
  const xor=[0,0],reads=[];
  labels.forEach((label,block)=>{if(label[0]){const helper=available[block];if(helper===undefined||(mask&(1<<helper)))throw Error('A repair reads an unavailable rack.');reads.push(helper);xor[0]^=COLUMNS[helper][0];xor[1]^=COLUMNS[helper][1];}});
  if(xor.some((value,bit)=>value!==COLUMNS[rack][bit]))throw Error('Repair does not reconstruct the original coded unit.');
  return {reachable:true,cost:reads.length,reads};
}
const atom=(relation,...names)=>({relation,terms:names.map(variable=>({variable}))});
export function serviceProgram(mask,dataLost,terminal=false) {
  const input=[['offline',1],['replica_pair',3],['failed',1],['depends',2],['in_group',2],['subgroup',2],['role_of',2],['user_role',2],['grants',2]];
  const facts=[];const fact=(relation,...tuple)=>facts.push({relation,tuple,cost:1});
  for(let rack=0;rack<4;rack++)if(mask&(1<<rack))fact('offline',rack);
  for(const [a,b] of [[0,1],[0,2],[1,2]])fact('replica_pair',a,b,5);
  if(dataLost)fact('failed',4);
  for(const edge of DEPENDS)fact('depends',...edge);
  fact('in_group',PLAYER,11);fact('in_group',BOT,14);
  if(terminal)fact('in_group',PLAYER,12);
  fact('subgroup',12,13);fact('subgroup',14,13);
  fact('role_of',11,15);fact('role_of',13,16);fact('user_role',BOT,17);
  fact('grants',15,4);fact('grants',16,5);fact('grants',17,4);
  return {domain:18,relations:[...input.map(([name,arity])=>({name,arity,input:true})),{name:'down',arity:1,input:false},{name:'member',arity:2,input:false},{name:'can_access',arity:2,input:false}],rules:[
    {head:atom('down','S'),body:[atom('failed','S')]},
    {head:atom('down','S'),body:[atom('offline','A'),atom('offline','B'),atom('replica_pair','A','B','S')]},
    {head:atom('down','S'),body:[atom('depends','S','D'),atom('down','D')]},
    {head:atom('member','U','G'),body:[atom('in_group','U','G')]},
    {head:atom('member','U','G'),body:[atom('member','U','H'),atom('subgroup','H','G')]},
    {head:atom('can_access','U','X'),body:[atom('member','U','G'),atom('role_of','G','R'),atom('grants','R','X')]},
    {head:atom('can_access','U','X'),body:[atom('user_role','U','R'),atom('grants','R','X')]},
  ],facts};
}
export function replayServices(mask,dataLost) {
  const down=new Set(dataLost?[4]:[]);
  if(popcount(mask&7)>=2)down.add(5);
  for(let pass=0;pass<SERVICES.length;pass++)for(const [service,dependency] of DEPENDS)if(down.has(dependency))down.add(service);
  return [...down].sort((a,b)=>a-b);
}
export function findFatal(atlas,goal='service',mask=0) {
  const candidates=[];
  for(let candidate=0;candidate<16;candidate++) {
    if((candidate&mask)!==mask)continue;
    const fatal=goal==='data'?atlas[candidate].dataLost:atlas[candidate].services.down.includes(8)&&!atlas[candidate].dataLost;
    if(fatal)candidates.push(candidate);
  }
  candidates.sort((a,b)=>popcount(a&~mask)-popcount(b&~mask)||a-b);
  const winner=candidates[0];
  return winner===undefined?null:{mask:winner,strikes:popcount(winner&~mask),targets:RACKS.map((_,rack)=>rack).filter(rack=>(winner&~mask)&(1<<rack)),checked:16,goal};
}
