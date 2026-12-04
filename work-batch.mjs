// Cold controller policy; kernels keep exact, bounded pulse budgets.
export function nextWorkBatch(current,elapsedMs,{max,targetMs=12,growth=4}={}){
 if(!Number.isSafeInteger(current)||current<1||!Number.isSafeInteger(max)||max<1||!Number.isFinite(elapsedMs)||elapsedMs<0||!Number.isFinite(targetMs)||targetMs<=0||!Number.isFinite(growth)||growth<1)throw RangeError('Invalid work batch measurement');
 return Math.max(1,Math.min(max,current*growth,Math.floor(current*targetMs/Math.max(0.1,elapsedMs))));
}
