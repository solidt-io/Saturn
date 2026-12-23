package dev.saturn.push

import android.content.Context
import android.os.Bundle
import expo.modules.kotlin.exception.Exceptions
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import org.unifiedpush.android.connector.UnifiedPush

class SaturnPushModule : Module() {
  private val context: Context
    get() = appContext.reactContext ?: throw Exceptions.ReactContextLost()

  override fun definition() = ModuleDefinition {
    Name("SaturnPush")
    Events("change")

    OnCreate {
      Endpoints.listener = { instance -> sendEvent("change", Bundle().apply { putString("instance", instance) }) }
    }
    OnDestroy {
      Endpoints.listener = null
    }

    /** The UnifiedPush distributors installed, such as ntfy. */
    Function("distributors") {
      val pm = context.packageManager
      UnifiedPush.getDistributors(context).map { pkg ->
        val name = runCatching { pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString() }.getOrDefault(pkg)
        mapOf("id" to pkg, "name" to name)
      }
    }

    Function("distributor") {
      UnifiedPush.getAckDistributor(context) ?: UnifiedPush.getSavedDistributor(context)
    }

    Function("useDistributor") { id: String ->
      UnifiedPush.saveDistributor(context, id)
    }

    /** Asks the distributor for an endpoint for one machine; it answers later, through the change event. */
    Function("register") { instance: String, vapid: String ->
      UnifiedPush.register(context, instance, "Saturn: $instance", vapid)
    }

    Function("unregister") { instance: String ->
      UnifiedPush.unregister(context, instance)
      Endpoints.clear(context, instance)
    }

    Function("endpoints") {
      Endpoints.all(context)
    }

    Function("setPreviews") { on: Boolean ->
      Notes.setPreviews(context, on)
    }

    Function("setForeground") { on: Boolean ->
      Endpoints.foreground = on
    }
  }
}
