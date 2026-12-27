use super::*;
use crate::host::*;
use citadel_platforms::containers::ContainerActionOutcome;

impl StackService {
    pub async fn change_host_state(
        &self,
        caller: SourceCaller,
        stack: Uuid,
        action: StackAction,
    ) -> Result<ContainerActionOutcome, StackError> {
        require_integration()?;
        let current = self
            .store
            .get_authorized(caller.actor, caller.administrator, stack)
            .await?;
        let Some(StackSpec::Host(selection)) = current.spec.as_ref().cloned() else {
            return Err(StackError::Forbidden);
        };
        let platform = current.platform_id.ok_or(StackError::NotFound)?;
        let target = self
            .store
            .host_sources()?
            .authorize_source(caller, platform, SourceAction::Control(stack))
            .await?;
        let slot = self
            .operations
            .clone()
            .try_acquire_owned()
            .map_err(|_| StackError::Conflict("Another Stack operation is running.".into()))?;
        let (tx, rx) = tokio::sync::oneshot::channel();
        let store = self.store.clone();
        let runtime = self.runtime.clone();
        let cancel = self.shutdown.child_token();
        let notifier = self.notifier.clone();
        if !self.tasks.spawn("stack.host.control",Box::pin(async move {
            let _slot=slot;
            let response=async {
                let repository=store.host_sources()?;
                let runtime=runtime.host_sources()?;
                let boot=runtime.inventory(&target,&selection,cancel.child_token()).await?.boot;
                let claim=repository.claim_control(caller,stack,target,action,boot).await?;
                let mut completed=0;
                let mut uncertain=false;
                let result=async {
                    let prepared=runtime.prepare_control(&claim,&cancel).await?;
                    if prepared.ids.iter().ne(claim.batch.members.keys()) {
                        return Err(StackError::ProjectIdentityChanged);
                    }
                    for (index,_) in prepared.ids.iter().enumerate() {
                        if cancel.is_cancelled(){return Err(StackError::Cancelled);}
                        let permit=repository.permit_control(&claim,index).await?;
                        uncertain=true;
                        if !runtime.control(&claim.target,permit,cancel.child_token()).await? {
                            uncertain=false;
                            return Err(StackError::ProjectIdentityChanged);
                        }
                        uncertain=false;
                        completed+=1;
                    }
                    Ok(ContainerActionOutcome{operation_id:claim.operation,findings:prepared.findings})
                }.await;
                repository.finish_control(&claim,completed,uncertain).await?;
                notifier.changed(stack,"stateChanged");
                if result.is_err() && (completed>0 || uncertain) {
                    return Err(StackError::PartialState(format!("Verified {completed} of {} approved containers. Check the current state before continuing.",claim.batch.members.len())));
                }
                result
            }.await;
            let _=tx.send(response);
            Ok(())
        })){return Err(StackError::Cancelled);}
        rx.await.map_err(|_| StackError::Cancelled)?
    }
}
