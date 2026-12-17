#include "my_application.h"

#include <flutter_linux/flutter_linux.h>

#include "flutter/generated_plugin_registrant.h"

struct _MyApplication {
  GtkApplication parent_instance;
  char** dart_entrypoint_arguments;
  gboolean initial_maximized;
  gboolean window_maximized;
  gboolean placement_initialized;
  gint normal_width;
  gint normal_height;
};

G_DEFINE_TYPE(MyApplication, my_application, GTK_TYPE_APPLICATION)

static gchar* window_state_path() {
  return g_build_filename(g_get_user_config_dir(), "dawal-pdf", "window.ini",
                          nullptr);
}

static void load_window_state(gint* width, gint* height, gboolean* maximized) {
  *width = 1360;
  *height = 860;
  *maximized = FALSE;
  g_autofree gchar* path = window_state_path();
  g_autoptr(GKeyFile) kf = g_key_file_new();
  if (!g_key_file_load_from_file(kf, path, G_KEY_FILE_NONE, nullptr)) {
    return;
  }
  gint w = g_key_file_get_integer(kf, "window", "width", nullptr);
  gint h = g_key_file_get_integer(kf, "window", "height", nullptr);
  if (w >= 640 && w <= 16000 && h >= 480 && h <= 16000) {
    *width = w;
    *height = h;
  }
  *maximized = g_key_file_get_boolean(kf, "window", "maximized", nullptr);
}

static void save_window_state(MyApplication* self) {
  g_autofree gchar* path = window_state_path();
  g_autofree gchar* dir = g_path_get_dirname(path);
  g_mkdir_with_parents(dir, 0700);
  g_autoptr(GKeyFile) kf = g_key_file_new();
  g_key_file_set_integer(kf, "window", "width", self->normal_width);
  g_key_file_set_integer(kf, "window", "height", self->normal_height);
  g_key_file_set_boolean(kf, "window", "maximized", self->window_maximized);
  g_key_file_save_to_file(kf, path, nullptr);
}

static gboolean on_window_state_event(GtkWidget* widget,
                                      GdkEventWindowState* event,
                                      MyApplication* self) {
  if (!self->placement_initialized) return FALSE;
  self->window_maximized =
      (event->new_window_state & GDK_WINDOW_STATE_MAXIMIZED) != 0;
  return FALSE;
}

static gboolean on_configure_event(GtkWidget* widget,
                                   GdkEventConfigure* event,
                                   MyApplication* self) {
  if (!self->placement_initialized) return FALSE;
  if (!self->window_maximized && event->width >= 640 && event->height >= 480) {
    self->normal_width = event->width;
    self->normal_height = event->height;
  }
  return FALSE;
}

static gboolean on_delete_event(GtkWidget* widget,
                                GdkEvent* event,
                                MyApplication* self) {
  if (self->placement_initialized) {
    save_window_state(self);
  }
  return FALSE;
}

// Called when first Flutter frame received.
static void first_frame_cb(MyApplication* self, FlView* view) {
  GtkWidget* toplevel = gtk_widget_get_toplevel(GTK_WIDGET(view));
  gtk_widget_show(toplevel);
  if (self->initial_maximized) {
    gtk_window_maximize(GTK_WINDOW(toplevel));
  }
  self->window_maximized = self->initial_maximized;
  self->placement_initialized = TRUE;
  gtk_window_present(GTK_WINDOW(toplevel));
}

// Implements GApplication::activate.
static void my_application_activate(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);

  load_window_state(&self->normal_width, &self->normal_height,
                    &self->initial_maximized);
  self->window_maximized = self->initial_maximized;
  self->placement_initialized = FALSE;

  GtkWindow* window =
      GTK_WINDOW(gtk_application_window_new(GTK_APPLICATION(application)));
  gtk_window_set_default_size(window, self->normal_width, self->normal_height);
  gtk_window_set_icon_name(window, "dawal-pdf");

  gtk_window_set_title(window, "Dawal PDF");

  g_signal_connect(window, "window-state-event",
                   G_CALLBACK(on_window_state_event), self);
  g_signal_connect(window, "configure-event", G_CALLBACK(on_configure_event),
                   self);
  g_signal_connect(window, "delete-event", G_CALLBACK(on_delete_event), self);

  g_autoptr(FlDartProject) project = fl_dart_project_new();
  fl_dart_project_set_dart_entrypoint_arguments(
      project, self->dart_entrypoint_arguments);

  FlView* view = fl_view_new(project);
  GdkRGBA background_color;
  // Background defaults to black, override it here if necessary, e.g. #00000000
  // for transparent.
  gdk_rgba_parse(&background_color, "#000000");
  fl_view_set_background_color(view, &background_color);
  gtk_widget_show(GTK_WIDGET(view));
  gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));

  // Show the window when Flutter renders.
  // Requires the view to be realized so we can start rendering.
  g_signal_connect_swapped(view, "first-frame", G_CALLBACK(first_frame_cb),
                           self);
  gtk_widget_realize(GTK_WIDGET(view));

  fl_register_plugins(FL_PLUGIN_REGISTRY(view));

  gtk_widget_grab_focus(GTK_WIDGET(view));
}

// Implements GApplication::local_command_line.
static gboolean my_application_local_command_line(GApplication* application,
                                                  gchar*** arguments,
                                                  int* exit_status) {
  MyApplication* self = MY_APPLICATION(application);
  // Strip out the first argument as it is the binary name.
  self->dart_entrypoint_arguments = g_strdupv(*arguments + 1);

  g_autoptr(GError) error = nullptr;
  if (!g_application_register(application, nullptr, &error)) {
    g_warning("Failed to register: %s", error->message);
    *exit_status = 1;
    return TRUE;
  }

  g_application_activate(application);
  *exit_status = 0;

  return TRUE;
}

// Implements GApplication::startup.
static void my_application_startup(GApplication* application) {
  // MyApplication* self = MY_APPLICATION(object);

  // Perform any actions required at application startup.

  G_APPLICATION_CLASS(my_application_parent_class)->startup(application);
}

// Implements GApplication::shutdown.
static void my_application_shutdown(GApplication* application) {
  // MyApplication* self = MY_APPLICATION(object);

  // Perform any actions required at application shutdown.

  G_APPLICATION_CLASS(my_application_parent_class)->shutdown(application);
}

// Implements GObject::dispose.
static void my_application_dispose(GObject* object) {
  MyApplication* self = MY_APPLICATION(object);
  g_clear_pointer(&self->dart_entrypoint_arguments, g_strfreev);
  G_OBJECT_CLASS(my_application_parent_class)->dispose(object);
}

static void my_application_class_init(MyApplicationClass* klass) {
  G_APPLICATION_CLASS(klass)->activate = my_application_activate;
  G_APPLICATION_CLASS(klass)->local_command_line =
      my_application_local_command_line;
  G_APPLICATION_CLASS(klass)->startup = my_application_startup;
  G_APPLICATION_CLASS(klass)->shutdown = my_application_shutdown;
  G_OBJECT_CLASS(klass)->dispose = my_application_dispose;
}

static void my_application_init(MyApplication* self) {}

MyApplication* my_application_new() {
  // Set the program name to the application ID, which helps various systems
  // like GTK and desktop environments map this running application to its
  // corresponding .desktop file. This ensures better integration by allowing
  // the application to be recognized beyond its binary name.
  g_set_prgname(APPLICATION_ID);

  return MY_APPLICATION(g_object_new(my_application_get_type(),
                                     "application-id", APPLICATION_ID, "flags",
                                     G_APPLICATION_NON_UNIQUE, nullptr));
}
