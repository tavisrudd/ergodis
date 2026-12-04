import {RecoveryEngine} from './engine.js';
import {Simulation} from './simulation.js';
import {STRIPES,RACKS,COLUMNS,SERVICES,findFatal,popcount} from './model.js';
const $=id=>document.getElementById(id),text=(id,value)=>{const el=$(id);if(el.textContent!==value)el.textContent=value;};
const engine=new RecoveryEngine();let ready=false,preparing=false,terminalBusy=false,hoverRack=null,cut=null,cutMask=null,lastTimeline='',lastServices='',lastIR='',lastFrame=performance.now(),wasOver=false,lastAxeState='';
const game=new Simulation(engine);game.scenario=$('scenario').value;game.onChange=render;
for(const button of document.querySelectorAll('[data-rack]'))button.querySelector('.rack-units').innerHTML=Array.from({length:STRIPES},()=>'<i></i>').join('');
function render() {
  if(!game)return;
  const offline=popcount(game.mask),operation=game.operation,plan=game.lastPlan;
  text('damage',`${offline} / 4`);$('damage-meter').value=offline;
  text('clock',`${game.time.toFixed(2)} s`);
  const reloadRemaining=Math.max(0,game.nextStrike-game.time),countdown=(Math.ceil(Math.max(0,reloadRemaining-1e-9)*10)/10).toFixed(1);
  const axeState=!game.started?'waiting':game.over?'finished':game.axeReady?'ready':'reloading';
  $('axe-readiness').dataset.state=axeState;
  text('axe-status',axeState==='waiting'?'Prepare before striking':axeState==='finished'?'Round finished':axeState==='ready'?'🪓 Axe ready — hit a rack or the bot':`⏳ Cannot hit yet — ${countdown} s`);
  text('axe-note',axeState==='reloading'?operation?.phase==='measuring'?'Countdown held while the real solve is measured.':game.paused?'Countdown paused. Resume or single-step to reload.':'The axe reloads for 4 simulated seconds after every rack or bot hit.':axeState==='ready'?'The whole rack card is a hit surface. Rack and bot hits share this reload.':'Rack and bot hits share one axe.');
  $('axe-reload').value=game.started?Math.max(0,4-reloadRemaining):0;
  if(lastAxeState!==axeState){lastAxeState=axeState;text('axe-announcement',axeState==='ready'?'Axe ready. You can hit again.':axeState==='reloading'?'Axe reloading. You cannot hit again for four simulated seconds.':axeState==='finished'?'Round finished.':'Prepare the atlas before striking.');}

  text('cooldown',operation?.phase==='measuring'?'Clock paused for real solver measurement':game.over?'Round finished':!game.axeReady?`Axe ready in ${(game.nextStrike-game.time).toFixed(1)} s`:'Axe ready · 4 s reload');
  text('shield',!ready?'Not prepared':game.shield?(game.scenario==='sequence'?(game.shieldExposed?'Exposed — maintenance':'Armored'):'Intact'):`Broken · ${Math.max(0,game.shieldUntil-game.time).toFixed(1)} s`);$('shield').className=game.shield?'good':'bad';
  text('bot-mode',operation?.route==='fresh'?'Fresh Ergodis Rust solve':operation?.route==='kernel'?'Compiled WebAssembly kernel':operation?.route==='cache'?'Cached optimal plan':game.shield?$('route').selectedOptions[0].textContent:'Fresh Ergodis Rust solve');
  const down=game.services?.down||[],verified=Boolean(game.services),lost=ready&&engine.atlas[game.mask].dataLost;
  text('application',!ready?'Ready to prepare':!verified?'Checking rules…':down.includes(8)?'Offline · player wins':'Online');$('application').className=down.includes(8)?'bad':'good';
  text('data-status',lost?'Protected data: unrecoverable':'Protected data: recoverable');
  for(const button of document.querySelectorAll('[data-rack]')) {
    const rack=Number(button.dataset.rack),failed=Boolean(game.mask&(1<<rack));
    button.disabled=!game.started||game.over||failed;
    button.setAttribute('aria-disabled',String(button.disabled||!game.axeReady));
    button.classList.toggle('reloading',game.started&&!game.over&&!failed&&!game.axeReady);
    button.title=failed?'Rack is already offline':!game.axeReady?`Cannot hit yet: ${countdown} s of axe reload remaining`:'Click anywhere on this rack to strike';
    button.querySelector('.rack-action').textContent=!game.started?'Prepare first':game.over?'Round finished':failed?'Already offline':game.axeReady?'🪓 Hit rack':`Wait ${countdown} s`;
    button.classList.toggle('offline',failed);button.classList.toggle('target',operation?.rack===rack);button.classList.toggle('helper',Boolean(operation?.plan?.reads.includes(rack)));button.classList.toggle('suggested',Boolean(cut&&cutMask===game.mask&&cut.targets.includes(rack)));
    const label=button.querySelector('.rack-state');label.textContent=failed?'× Offline':operation?.plan?.reads.includes(rack)?'Recovery helper':'Healthy';
    button.setAttribute('aria-label',`Strike rack ${RACKS[rack]}, ${failed?'offline':'healthy'}, ${STRIPES} coded units`);
  }
  $('hit-bot').disabled=!game.started||game.over;$('hit-bot').setAttribute('aria-disabled',String($('hit-bot').disabled||!game.axeReady||!game.shieldExposed));$('hit-bot').querySelector('small').textContent=game.started&&!game.over&&!game.axeReady?`Wait ${countdown} s for the axe`:game.scenario==='sequence'?(game.shieldExposed?'Exposed: force fresh search for 12 s':game.shield?'Armored outside parity maintenance':'Already using fresh search'):'Force fresh search for 12 s';
  text('bot-state',game.over?'Round finished':!game.started?'Waiting for preparation':operation?`${({measuring:'Measuring fresh solve',planning:'Waiting for optimal plan',moving:'Moving to repair',transferring:'Reconstructing'})[operation.phase]} · rack ${RACKS[operation.rack]}`:'Watching for failures');
  const phase=operation?.phase==='measuring'?'planning':operation?.phase;
  document.querySelectorAll('[data-stage]').forEach(el=>el.classList.toggle('active',el.dataset.stage===phase));
  $('bot-progress').value=operation&&Number.isFinite(operation.until)?Math.max(0,Math.min(1,(game.time-operation.started)/Math.max(.001,operation.until-operation.started))):0;
  if(plan){text('measured',`${plan.ms.toFixed(3)} ms`);text('modeled',`${(plan.ms*plan.factor/1000).toFixed(3)} s · ×${plan.factor}`);text('read-count',`${plan.totalReads} · ${plan.cost} / stripe`);text('plan-status',`${plan.retained?'Optimal plan retained · helpers survive · no search':({cache:'Cached optimal plan · no search',kernel:'Compiled kernel · no search',fresh:'Fresh Rust solve · same exact optimum'})[plan.route]}. Helpers: ${plan.reads.map(rack=>RACKS[rack]).join(' + ')}. Worker wall time: ${plan.worker_wall_ms.toFixed(1)} ms, separate from the modeled delay.`);}
  else{text('measured','—');text('modeled','—');text('read-count','—');text('plan-status','Optimal means minimum fragment reads under the current rack availability.');}
  if(operation?.phase==='measuring'){text('measured','Measuring…');text('modeled','After measurement');text('read-count','Pending');text('plan-status','Fresh Rust solve running. The bot bypasses its prepared plans and kernels. Simulated time pauses during measurement.');}
  else if(plan&&plan.mask!==game.mask)text('plan-status',!operation&&game.mask===0?'Last recovery completed. Its measured planning time is shown above.':'Previous plan superseded by the new rack availability. Its measured latency is retained above; it cannot authorize the next repair.');
  const serviceKey=JSON.stringify([game.mask,down,game.services?.production,ready]);
  if(lastServices!==serviceKey){lastServices=serviceKey;$('services').innerHTML=SERVICES.map(service=>`<div class="service-node ${down.includes(service.id)?'down':''}"><strong>${service.name}</strong><small>${!verified?'Awaiting check':down.includes(service.id)?'× Down':'✓ Up'}</small></div>`).join('');
    text('cascade',down.includes(5)?'Metadata loses quorum → object storage and identity go down → front-end API → application. Datalog closure independently checked.':lost?'Surviving fragments cannot reconstruct protected data → object storage → API → application. Datalog closure checked.':verified?'Metadata quorum holds. The checked dependency closure keeps the application online.':'Metadata is a toy 2-of-3 quorum. Evaluating the same dependency rules used by the vulnerability example.');}
  $('pause').disabled=!game.started||game.over;text('pause',game.paused?'Resume':'Pause');$('step').disabled=!game.started||game.over||operation?.phase==='measuring'; $('terminal').disabled=!game.started||preparing||terminalBusy;
  if(game.services?.production)text('access-route','Checked production route: Player → maintenance group → production operators → production role → metadata. The same nested-group rules as the access example.');
  else text('access-route','Production access is locked. The terminal adds a maintenance-group membership; Datalog checks the route to production.');
  const timelineKey=JSON.stringify(game.events);
  if(timelineKey!==lastTimeline){lastTimeline=timelineKey;$('timeline').innerHTML=game.events.map(event=>`<li><time>${event.time.toFixed(2)} s</time><strong>${escape(event.title)}</strong><p>${escape(event.text)}</p></li>`).join('');}
  const irKey=JSON.stringify([game.mask,plan?.mask,plan?.route,game.services?.certificate]);
  if(irKey!==lastIR&&ready){lastIR=irKey;$('ir').textContent=JSON.stringify({model:{stripes:STRIPES,coded_vectors:COLUMNS,offline_mask:game.mask,metadata_quorum:'2 of 3'},preparation:engine.preparation,bot:plan?{route:plan.route,source_availability:plan.mask,original_availability:plan.origin_mask??plan.mask,retained_under_choice_removal:Boolean(plan.retained),target_rack:RACKS[plan.rack],reads:plan.reads.map(rack=>RACKS[rack]),optimal_cost_per_stripe:plan.cost,measured_ms:plan.ms,worker_wall_ms:plan.worker_wall_ms}:null,datalog:game.services?{evaluate_ms:game.services.evaluate_ms,check_ms:game.services.check_ms,checked:game.services.checked,down:game.services.down,production_access:game.services.production,derivations:game.services.derivations,record:game.services.certificate}:null},null,2);}
  const adviceStale=cutMask!==null&&cutMask!==game.mask,result=$('terminal-result');result.classList.toggle('superseded',adviceStale);
  const staleNote=result.querySelector('.terminal-stale');if(staleNote)staleNote.hidden=!adviceStale;
  $('round-result').hidden=!game.over;
  if(game.over&&!wasOver)$('round-result').scrollIntoView({block:'center',behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});wasOver=game.over;
  if(game.over){text('outcome-title',lost?'You found fatal data loss.':'You knocked the application offline.');text('outcome-explanation',lost?'No surviving fragment combination reconstructs the protected data. Ergodis confirms the loss.':'The metadata quorum failed, and checked Datalog rules traced the cascade. Protected data is still recoverable.');}
  if(ready&&hoverRack!==null&&!(game.mask&(1<<hoverRack))){const predicted=engine.atlas[game.mask|(1<<hoverRack)];text('target-hint',`🪓 Rack ${RACKS[hoverRack]}: ${STRIPES} coded units. Immediate impact: ${predicted.services.down.length} services down; protected data ${predicted.dataLost?'unrecoverable':'still recoverable'}. Prediction from the checked atlas.`);}
  else text('target-hint','🪓 Click a healthy rack to take all its coded units offline. A = data, B = data, ⊕ = XOR parity.');
  document.documentElement.dataset.gameMask=String(game.mask);document.documentElement.dataset.gamePhase=operation?.phase||'idle';document.documentElement.dataset.gameShield=game.shield?'intact':'broken';document.documentElement.dataset.gameOutcome=game.over?(lost?'data-loss':'service-outage'):'playing';
}
function escape(value){return String(value).replace(/[&<>"']/g,char=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[char]));}
function frame(now){const dt=Math.min(.1,(now-lastFrame)/1000);lastFrame=now;if(!game.paused)game.advance(dt);requestAnimationFrame(frame);}
$('prepare').addEventListener('click',async()=>{if(preparing||ready)return;preparing=true;$('prepare').disabled=true;text('prepare','Preparing…');try{const result=await engine.prepare((message,index)=>{text('preparation',message);$('prepare').setAttribute('aria-busy','true');document.documentElement.dataset.preparedCases=String(index);});ready=true;text('preparation',`Prepared ${result.availability_states} availability states · ${result.plans} exact recovery answers (${result.reachable_plans} plans) · ${result.table_bytes} bytes of kernel tables · ${result.wall_ms.toFixed(1)} ms total preparation`);$('prepare').hidden=true;for(const id of ['pause','step','reset'])$(id).hidden=false;document.documentElement.dataset.gameReady='true';game.start();}catch(error){text('preparation','Preparation unconfirmed: '+error.message);$('prepare').disabled=false;text('prepare','Retry preparation');}finally{preparing=false;$('prepare').setAttribute('aria-busy','false');render();}});
function blockedHit(){if(game.started&&!game.over&&!game.axeReady){text('axe-announcement',`Cannot hit yet. ${(Math.ceil(Math.max(0,game.nextStrike-game.time-1e-9)*10)/10).toFixed(1)} seconds of reload remaining${game.paused?'; the countdown is paused':''}.`);$('axe-readiness').classList.remove('blocked-attempt');void $('axe-readiness').offsetWidth;$('axe-readiness').classList.add('blocked-attempt');}}
function hitRack(rack){if(!game.strike(rack))blockedHit();}
function hitBot(){if(!game.hitBot()){blockedHit();if(game.axeReady&&game.scenario==='sequence'){text('axe-announcement',game.shield?'The shield is armored. Find its maintenance window during a parity rebuild.':'The bot is already solving repairs from scratch.');game.log('Shield hit blocked',game.shield?'Armored outside a parity-rebuild maintenance window.':'The bot is already solving repairs from scratch.');}}}
for(const button of document.querySelectorAll('[data-rack]')){button.addEventListener('click',()=>hitRack(Number(button.dataset.rack)));for(const event of ['pointerenter','focus'])button.addEventListener(event,()=>{hoverRack=Number(button.dataset.rack);render();});for(const event of ['pointerleave','blur'])button.addEventListener(event,()=>{hoverRack=null;render();});}
$('hit-bot').addEventListener('click',hitBot);
$('pause').addEventListener('click',()=>{game.paused=!game.paused;render();});
$('step').addEventListener('click',()=>{game.paused=true;game.advance(1);render();});
$('reset').addEventListener('click',()=>{cut=null;cutMask=null;game.reset();if(ready)game.start();$('terminal-result').hidden=true;render();scrollTo({top:0,behavior:matchMedia('(prefers-reduced-motion: reduce)').matches?'instant':'smooth'});});
$('play-again').addEventListener('click',()=>$('reset').click());
$('scenario').addEventListener('change',()=>{game.scenario=$('scenario').value;$('reset').click();const intro=$('challenge-intro');text('challenge-intro',intro.dataset[game.scenario]||(game.scenario==='sequence'?'Find an order of strikes the bot cannot recover from. Watch its priorities and maintenance windows.':'Strike racks, compare prepared and fresh recovery, and explore the service dependency graph.'));});
$('route').addEventListener('change',()=>{game.route=$('route').value;render();});
$('factor').addEventListener('change',()=>{game.factor=Number($('factor').value);render();});
$('transfer').addEventListener('change',()=>{game.transfer=Number($('transfer').value);render();});
async function terminal(){if(!ready||terminalBusy)return;terminalBusy=true;const requestEpoch=game.epoch;$('terminal').disabled=true;try{await game.unlock();if(requestEpoch!==game.epoch)return;cut=findFatal(engine.atlas,$('objective').value,game.mask);cutMask=game.mask;$('terminal-result').hidden=false;
  if(cut){$('terminal-result').innerHTML=`<p class="terminal-stale" role="status" hidden>Superseded: rack availability changed since this advice. Open the terminal again for the current state.</p><strong>${cut.strikes} additional rack ${cut.strikes===1?'strike':'strikes'}: ${cut.targets.map(rack=>RACKS[rack]).join(' + ')||'already down'}</strong><p>${cut.goal==='service'?'Application down; protected data remains reconstructible.':'Protected data becomes unrecoverable.'} All 16 availability states were evaluated by Ergodis; recovery witnesses replayed and Datalog certificates independently checked. No smaller eligible simultaneous cut meets this objective from the current state.</p><p>Execute the highlighted targets yourself. Every hit uses the normal four-second axe reload, and the bot keeps repairing. ${game.scenario==='sequence'?'Sequence to investigate: start a slow parity rebuild → wait for the shield maintenance window → hit the cache shield → strike the critical targets between reloads. The bot prioritizes metadata over parity repairs.':'Suggested sequence: hit the bot → strike one target → wait for the axe reload → strike the other.'} That sequence is a suggestion, not a proved temporal optimum.</p>`;}
  else $('terminal-result').innerHTML=`<p class="terminal-stale" role="status" hidden>Superseded: rack availability changed since this advice. Open the terminal again for the current state.</p><p>No additional cut meets this objective from the current state. Reset to inspect the healthy topology.</p>`;
}catch(error){cutMask=null;text('terminal-result','Terminal result unconfirmed: '+error.message);$('terminal-result').hidden=false;}finally{terminalBusy=false;render();}}
$('terminal').addEventListener('click',terminal);$('objective').addEventListener('change',()=>{if(game.terminal)void terminal();});
window.addEventListener('keydown',event=>{if(!game.started||event.repeat||event.ctrlKey||event.metaKey||event.altKey||event.target.closest('input,select,textarea'))return;const key=event.key.toLowerCase();if(/^[1-4]$/.test(key)){event.preventDefault();hitRack(Number(key)-1);}else if(key==='b'){event.preventDefault();hitBot();}else if(key==='p'){event.preventDefault();$('pause').click();}else if(key==='.') {event.preventDefault();$('step').click();}});
window.addEventListener('pagehide',()=>engine.close());
render();$('prepare').disabled=false;document.documentElement.dataset.gameLoaded='true';requestAnimationFrame(frame);
// The browser harness imports the same running model to check engine parity and timing transitions.
export {engine,game};
