use std::sync::Arc;

use nicecooling_api::errors::Result;
use zbus::Connection;
use zbus::interface;
use zbus::message::Header;
use zbus::object_server::ObjectServer;

use super::Hub;

pub struct GraphSensor {
    hub: Arc<Hub>,
    id: String,
}

impl GraphSensor {
    pub fn new(hub: Arc<Hub>, id: String) -> Self {
        Self { hub, id }
    }
}

#[interface(name = "io.github.cappyt.NiceCooling1.GraphSensor")]
impl GraphSensor {
    async fn set_definition(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
        name: &str,
        unit: &str,
    ) -> Result<()> {
        self.hub
            .authorize(connection, &header, "GraphSensor", "SetDefinition", None)
            .await?;
        self.hub.set_graph_definition(&self.id, name, unit)?;
        // The definition is stored: a failure here does not fail the call.
        if let Err(e) = super::replace_sensor(server, &self.hub, &self.id).await {
            eprintln!(
                "nicecoolingd: cannot register the sensor {} again: {e}",
                self.id
            );
        }
        // A Delete during the replace removed the objects before the add: remove them again. A
        // Delete after this check removes them itself.
        if !self.hub.is_graph_sensor(&self.id) {
            let _ = super::unregister_sensor(server, &self.id).await;
        }
        Ok(())
    }

    async fn delete(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> Result<()> {
        self.hub
            .authorize(connection, &header, "GraphSensor", "Delete", None)
            .await?;
        self.hub.delete_graph_sensor(&self.id)?;
        let (server, id) = (server.clone(), self.id.clone());
        self.hub.spawn(async move {
            let _ = super::unregister_sensor(&server, &id).await;
        });
        Ok(())
    }
}
