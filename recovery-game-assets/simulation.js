import {RACKS,STRIPES,sourceFor,replay} from './model.js';
export class Simulation {
  constructor(engine,onChange=()=>{}){this.engine=engine;this.onChange=onChange;this.factor=1000;this.transfer=3;this.scenario='training';this.reset();}
  reset(){this.epoch=(this.epoch||0)+1;this.time=0;this.mask=0;this.strikes=0;this.nextStrike=0;this.shieldUntil=0;this.operation=null;this.suspended=null;this.paused=false;this.started=false;this.over=false;this.terminal=false;this.services=null;this.events=[];this.lastPlan=null;this.log('Ready','Prepare the atlas, then strike.');}
  get axeReady(){return this.time+1e-9>=this.nextStrike;}
  get shieldExposed(){return this.scenario!=='sequence'||Boolean(this.shield&&this.operation?.rack===3&&this.operation.phase==='transferring');}
  get shield(){return this.time>=this.shieldUntil;}
  log(title,text){this.events.unshift({time:this.time,title,text});this.events.length=Math.min(this.events.length,20);this.onChange(this);}
  start(){this.started=true;this.log('Round started','Find a fatal rack combination before the bot rebuilds.');this.refreshServices();}
  strike(rack){if(!this.started||this.over||!this.axeReady||this.mask&(1<<rack))return false;this.mask|=1<<rack;this.strikes++;this.nextStrike=this.time+4;this.retainOrInvalidate();this.log('Rack '+RACKS[rack]+' down',`${STRIPES} coded units unavailable. Repairs using this rack must replan.`);this.refreshServices();this.planNext();return true;}
  hitBot(){if(!this.started||this.over||!this.axeReady||!this.shieldExposed)return false;this.shieldUntil=this.time+12;this.nextStrike=this.time+4;this.invalidate();this.log('Fast recovery disabled','For 12 simulated seconds, the bot cannot use cached plans or compiled kernels. Each repair needs a fresh exact Rust solve; bot travel also slows as a game effect.');this.refreshServices();this.planNext();return true;}
  retainOrInvalidate(){const op=this.operation;this.epoch++;
    if(this.scenario==='sequence'&&op?.rack===3&&(this.mask&7)){this.suspended={...op,suspendedAt:this.time};this.operation=null;this.log('Metadata takes priority','The bot pauses the parity rebuild to restore a quorum replica. Cached recovery can finish before the next axe reload.');return;}
    if(op?.plan&&op.plan.reads.every(rack=>!(this.mask&(1<<rack)))){
      const {available}=sourceFor(this.mask),labels=available.map(rack=>[Number(op.plan.reads.includes(rack))]),checked=replay(this.mask,op.rack,labels,available);
      if(checked.cost!==op.plan.cost)throw Error('Retained repair cost changed.');
      // Removing choices cannot improve the old optimum; its surviving witness still attains it.
      this.operation=op;this.lastPlan={...this.lastPlan,origin_mask:this.lastPlan.origin_mask??this.lastPlan.mask,mask:this.mask,retained:true};
      this.log('Optimal plan retained','The new failure misses every repair helper. The valid optimal witness and transfer progress survive; no search.');
    }else this.operation=null;
  }
  invalidate(){this.epoch++;this.operation=null;}
  async refreshServices(){const epoch=this.epoch,mask=this.mask;try{const result=await this.engine.services(mask,this.terminal);if(epoch!==this.epoch||mask!==this.mask)return;this.services=result;this.onChange(this);if(result.down.includes(8)&&!this.over){this.over=true;this.invalidate();this.log(this.engine.atlas[mask].dataLost?'Fatal data loss':'System knocked over',this.engine.atlas[mask].dataLost?'Protected data is unrecoverable from the surviving racks.':'Datalog confirms the metadata cascade. Stored data remains recoverable.');}}catch(error){if(epoch===this.epoch){this.paused=true;this.log('Engine error',error.message);}}}
  async planNext(){if(!this.started||this.over||this.operation||!this.mask)return;
    const shield=this.shield,rack=RACKS.findIndex((_,rack)=>(this.mask&(1<<rack))&&(!shield||this.engine.atlas[this.mask].plans[rack].reachable));
    if(rack<0){this.log('No recoverable rack','The surviving fragments cannot restore an offline rack.');return;}
    if(this.scenario==='sequence'&&rack===3&&this.suspended?.plan&&this.suspended.plan.reads.every(helper=>!(this.mask&(1<<helper)))){
      const saved=this.suspended,remaining=Math.max(0,saved.until-saved.suspendedAt),{available}=sourceFor(this.mask);replay(this.mask,rack,available.map(helper=>[Number(saved.plan.reads.includes(helper))]),available);
      this.operation={...saved,started:this.time,until:this.time+remaining};this.suspended=null;this.log('Parity rebuild resumed','Its surviving witness and saved progress are reused.');return;
    }
    const epoch=this.epoch,mask=this.mask,route=shield?(this.route||'cache'):'fresh',wallStart=performance.now();
    this.operation={phase:'measuring',rack,started:this.time,until:Infinity,route};this.onChange(this);
    try{const plan=route==='fresh'?await this.engine.fresh(mask,rack):this.engine.prepared(mask,rack,route);
      if(epoch!==this.epoch||mask!==this.mask||this.over)return;
      if(!plan.reachable){this.operation=null;this.log('No recovery plan','Fresh Rust confirms that surviving fragments cannot reconstruct this rack.');this.refreshServices();return;}
      this.lastPlan={...plan,rack,mask,worker_wall_ms:performance.now()-wallStart,factor:this.factor};
      const delay=plan.ms*this.factor/1000;
      this.operation={phase:'planning',rack,started:this.time,until:this.time+delay,route,plan,travel:shield?.25:1.5,transfer:this.scenario==='sequence'&&rack===3?6:this.transfer};
      this.log(route==='fresh'?'Fresh optimal plan':'Optimal plan ready',`${plan.ms.toFixed(3)} ms measured · ${plan.totalReads} total reads · ${delay.toFixed(2)} s modeled planning wait.`);
    }catch(error){if(epoch===this.epoch){this.operation=null;this.paused=true;this.log('Recovery unconfirmed',error.message);}}
  }
  advance(seconds){if(!this.started||this.over||this.operation?.phase==='measuring')return;this.time+=seconds;
    let op=this.operation;
    while(op&&op.phase!=='measuring'&&this.time>=op.until){
      if(op.phase==='planning'){op={...op,phase:'moving',started:op.until,until:op.until+op.travel};this.operation=op;this.log('Bot moving',`Travel to rack ${RACKS[op.rack]}: ${op.travel.toFixed(2)} simulated seconds.`);}
      else if(op.phase==='moving'){op={...op,phase:'transferring',started:op.until,until:op.until+op.transfer};this.operation=op;this.log('Reconstruction',`Replaying ${op.plan.totalReads} reads across ${STRIPES} stripes. Transfer duration is simulated.`);}
      else{this.mask&=~(1<<op.rack);this.epoch++;this.operation=null;this.log('Rack '+RACKS[op.rack]+' restored','Redundancy restored; the damage meter falls.');this.refreshServices();this.planNext();break;}
    }
    this.onChange(this);
  }
  async unlock(){if(!this.started)return;this.terminal=true;const epoch=this.epoch,mask=this.mask,result=await this.engine.services(mask,true);if(epoch!==this.epoch||mask!==this.mask){this.refreshServices();return;}this.services=result;this.log('Production route confirmed','Player → maintenance → production operators → role → metadata. Datalog certificate checked.');return result;}
}
